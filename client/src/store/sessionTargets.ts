import { createSignal } from "solid-js";
import { sessionBindingIdentity, type Session } from "../ui/sessions/types";

// Keep one row key for the common case. A duplicate in another project
// must remain resolvable, two in the same project must be ambiguous.
type Index = Map<string, string | Set<string>>;

function add(index: Index, key: string, id: string) {
  const match = index.get(key);
  if (match === undefined) index.set(key, id);
  else if (typeof match === "string") index.set(key, new Set([match, id]));
  else match.add(id);
}

function drop(index: Index, key: string, id: string) {
  const match = index.get(key);
  if (typeof match === "string") index.delete(key);
  else if (match?.delete(id) && match.size === 1) index.set(key, match.values().next().value!);
}

/** Update before reconcile mutates an existing row. Only current catalog
 * keys are retained. The caller checks the live row and project on resolution. */
export function createSessionTargets() {
  const byId: Index = new Map(), byName: Index = new Map();
  const [revision, changed] = createSignal(undefined, { equals: false });
  const [archiveRevision, membershipChanged] = createSignal(0);

  function update(before: Session | undefined, after: Session | undefined) {
    if (before && after && (before.state === "archived") !== (after.state === "archived")) membershipChanged(n => n + 1);
    const previous = before?.state === "archived" ? undefined : before;
    const next = after?.state === "archived" ? undefined : after;
    if (previous?.name === next?.name && previous?.runId === next?.runId && previous?.launchId === next?.launchId) return;
    if (previous) {
      drop(byName, previous.name, previous.key);
      const identity = sessionBindingIdentity(previous);
      if (identity) drop(byId, identity, previous.key);
    }
    if (next) {
      add(byName, next.name, next.key);
      const identity = sessionBindingIdentity(next);
      if (identity) add(byId, identity, next.key);
    }
    changed();
  }

  function resolve(host: string, identity: string, name: string, read: (key: string) => Session | undefined): Session | "ambiguous" | undefined {
    revision();
    const ids = identity ? byId.get(identity) : byName.get(name);
    if (ids === undefined) return;
    if (typeof ids === "string") {
      const row = read(ids);
      return row?.computer === host ? row : undefined;
    }
    let result: Session | undefined;
    for (const id of ids) {
      const row = read(id);
      if (!row || row.computer !== host) continue;
      if (result) return "ambiguous";
      result = row;
    }
    return result;
  }

  function creationTarget(host: string, launchId: string | undefined, name: string, read: (key: string) => Session | undefined) {
    return resolve(host, sessionBindingIdentity({ launchId }), name, read);
  }

  return { update, resolve, creationTarget, archiveRevision };
}
