import { expect, it, vi } from "vitest";
import type { Session } from "../ui/sessions/types";
import { groupProjects, orderGroupedSessions, type SessionGroupMember } from "../ui/sessions/session-groups";
import { addProviderGroups } from "./providerSessionGroups";

const session = (n: number) => ({ key: "session" + n, launchId: "launch" + n,
  runId: "run" + n, conversationId: "conversation" + n } as Session);
const report = (...indexes: number[]) => ({ generation: "activation", groups: [{
  id: "main", label: "Group", members: indexes.map(n => ({
    launch: session(n).launchId!, run: session(n).runId!, conversation: session(n).conversationId!,
    machine: "owner", label: String(n), primary: false,
  })),
}] });
const owner = () => "owner";
const sources = new Map([["one.test", report(1)]]);

it("uses the whole binding and omits ambiguous providers or catalog rows", () => {
  const first = session(1);
  const match = (row: Session, machine = owner) => addProviderGroups(new Map(), () => [row], machine, sources);
  expect(match(first).size).toBe(1);
  expect(match(first, () => "other").size).toBe(0);
  for (const change of [{ runId: "new" }, { launchId: undefined }, { conversationId: "new" },
    { archiveId: "gone" }, { state: "archived" as const }]) expect(match({ ...first, ...change }).size).toBe(0);
  const duplicate = { ...first, key: "alias", runId: "previous" };
  expect(addProviderGroups(new Map(), () => [first, duplicate], owner, sources).size).toBe(0);
  const conflict = new Map(sources).set("two.test", report(1, 2));
  expect([...addProviderGroups(new Map(), () => [first, session(2)], owner, conflict).keys()]).toEqual(["session2"]);
  const native: SessionGroupMember = { group: "managed", placement: "collect", order: 0, label: "Editor", primary: true };
  const prior = new Map([[first.key, native]]);
  expect(addProviderGroups(prior, () => [first], owner, sources).get(first.key)).toBe(native);
});

it("namespaces identical group IDs, leaves projects intact and reads a large fleet once", () => {
  const rows = vi.fn(() => Array.from({ length: 20_000 }, (_, i) => session(i)));
  addProviderGroups(new Map(), rows, owner, new Map());
  expect(rows).not.toHaveBeenCalled();
  const index = addProviderGroups(new Map(), rows, owner, new Map([
    ["one.test", report(4, 1)], ["two.test", report(2, 3)],
  ]));
  expect(rows).toHaveBeenCalledOnce();
  expect(index.size).toBe(4);
  const listed = [1, 3, 5, 2, 4].map(session);
  expect(orderGroupedSessions(listed, index)).toEqual([4, 1, 2, 3, 5].map(session));
  const projects = new Map([["a", listed.slice(0, 3)], ["b", listed.slice(3)]]);
  expect(groupProjects(projects, index)).toBe(projects);
});
