import type { Session } from "../ui/sessions/types";
import type { GitOut } from "../types";
import { identity, idOf, matchesIdentity, type GitHint } from "./catalogStart";

export const GIT_ROWS = 48;
export const gitPath = (s: Session) => s.state === "archived" || s.gitMetadataState === "not_repo"
  ? "" : s.gitRoot || s.cwdCanonical || s.cwdPath;
const folderKey = (s: Session) => JSON.stringify([s.computer, gitPath(s)]);
type Facts = { value: Record<string, unknown>; at: number; lastKnown?: boolean };
type Previous = {
  target: NonNullable<ReturnType<typeof identity>>;
  cwd: string;
  fact: Facts;
};
const cwd = (s: Session) => s.cwdCanonical || s.cwdPath;
const waiting = new Set(["service_unavailable", "source_offline", "details_unavailable",
  "detail_source_unavailable", "awaiting_service", "git_catalog_pending"]);

function interrupted(v: Facts["value"], prior: Facts["value"]) {
  return (v.state === "unavailable" || v.state === "timeout" || v.state === "changed_during_check")
    && (!v.root || v.root === prior.root) && (!v.branch || v.branch === prior.branch)
    && (!v.upstream || v.upstream === prior.upstream) && (!v.detached || prior.detached === true);
}

function sameCheckout(old: Previous, s: Session) {
  // Watch can send the session before checkout discovery finishes. Keep a
  // display hint through that gap only at the same working directory.
  const pending = s.gitMetadataState === "unavailable";
  return matchesIdentity(old.target, s) && old.cwd === cwd(s) && !!gitPath(s) && !s.gitDetached
    && (s.gitRoot ? s.gitRoot === old.fact.value.root : pending)
    && (s.branch ? s.branch === old.fact.value.branch : pending);
}

/** Never persist a clean indicator, a capability or an unverified remote. */
export function gitHint(row: Session): GitHint | undefined {
  const id = identity(row), g = row.git;
  if (!id || !g?.localFresh || !g.receivedAt || !row.branch || row.gitDetached || !row.gitRoot
      || row.gitRoot !== g.root || !g.changedKnown || !(g.changed || (g.remoteVerified && (g.ahead || g.behind)))) return;
  return { ...id, root: row.gitRoot, branch: row.branch, at: g.receivedAt, changed: g.changed,
    ahead: g.remoteVerified && g.aheadKnown ? g.ahead : undefined, behind: g.remoteVerified && g.behindKnown ? g.behind : undefined };
}

/** Only the currently visible/selected rows retain Git display facts. */
export function createGitProjection(port: {
  row(id: string): Session | undefined;
  status(computer: string): string | undefined;
  patch(id: string, git: Session["git"]): void;
}, clock = () => Date.now()) {
  let wanted = new Set<string>();
  let rowsByFolder = new Map<string, string[]>();
  const facts = new Map<string, Facts>();
  const startup = new Map<string, GitHint>();
  // A live stream describes a folder. A disconnected view may only keep
  // what this very row displayed, never grant it to a new run at that path.
  const previous = new Map<string, Previous>();
  const project = (s: Session, remember = false): Session["git"] => {
    if (!wanted.has(s.key)) return undefined;
    const status = port.status(s.computer);
    const active = status === "live" ? facts.get(folderKey(s)) : undefined;
    const old = previous.get(s.key);
    const fallback = old && (status === "live" || status === "reconnecting" || status === "probing")
      && (!active || interrupted(active.value, old.fact.value)) && sameCheckout(old, s);
    const fact = fallback ? old.fact : active;
    if (!fact || fact.value.state === "not_repo") {
      previous.delete(s.key);
      return undefined;
    }
    const v = fact.value, number = (key: string) => typeof v[key] === "number" && Number.isSafeInteger(v[key]) && (v[key] as number) >= 0 ? v[key] as number : undefined;
    const changed = number("changed_files"), ahead = number("ahead"), behind = number("behind");
    const scope = (!s.gitRoot || v.root === s.gitRoot) && (!s.branch || v.branch === s.branch || (s.gitDetached && v.detached === true));
    const lastKnown = !!fallback || !!fact.lastKnown;
    if (lastKnown && !scope) {
      previous.delete(s.key);
      return undefined;
    }
    const local = !lastKnown && v.state === "ok" && changed !== undefined && scope;
    // Catalog writes precede Git invalidations in a batch. Only remember
    // the final paint, or a new run could inherit a retiring stream.
    if (remember && !lastKnown) {
      const target = local && s.gitRoot && s.branch && !s.gitDetached && !v.detached && !v.unborn && identity(s);
      if (target) previous.set(s.key, { target, cwd: cwd(s), fact });
      else previous.delete(s.key);
    } else if (old && !fallback && !sameCheckout(old, s)) previous.delete(s.key);
    const age = typeof v.remote_age_seconds === "number" && v.remote_age_seconds >= 0 ? v.remote_age_seconds : undefined;
    const upstream = typeof v.upstream === "string" ? v.upstream : "";
    const remote = local && !!upstream.trim() && v.remote_state === "verified" && age !== undefined && age < 60;
    return { changed: changed ?? 0, ahead: ahead ?? 0, behind: behind ?? 0, conflicts: number("conflicts"),
      state: remote ? changed ? "diff" : ahead ? "push" : behind ? "pull" : "synced" : "unknown",
      streamed: true, lastKnown, localFresh: local, remoteVerified: remote, receivedAt: fact.at, remoteAge: age,
      changedKnown: changed !== undefined, aheadKnown: ahead !== undefined, behindKnown: behind !== undefined,
      countsKnown: changed !== undefined && ahead !== undefined && behind !== undefined,
      root: typeof v.root === "string" ? v.root : gitPath(s),
      upstream,
      detached: v.detached === true, unborn: v.unborn === true,
    };
  };
  const rebind = () => {
    const priorRows = rowsByFolder;
    rowsByFolder = new Map();
    let restored = false;
    for (const id of wanted) {
      const row = port.row(id);
      if (!row) { previous.delete(id); continue; }
      if (port.status(row.computer) !== "live" || !gitPath(row)) continue;
      const key = folderKey(row);
      // The first subscription can name a subfolder until Watch resolves
      // its checkout. Carry counts only across that same observed scope.
      if (!facts.has(key) && row.gitRoot && row.branch && !row.gitDetached && row.gitMetadataState === "ok") {
        const from = JSON.stringify([row.computer, row.cwdCanonical || row.cwdPath]);
        const prior = priorRows.get(from)?.includes(id) && facts.get(from);
        if (prior && prior.value.state === "ok" && prior.value.root === row.gitRoot
            && prior.value.branch === row.branch && !prior.value.detached) {
          facts.set(key, { ...prior, lastKnown: true });
          restored = true;
        }
      }
      const hint = startup.get(id);
      if (hint && (row.gitRoot || row.gitMetadataState !== "unavailable")) {
        startup.delete(id);
        const age = clock() - hint.at;
        if (!facts.has(key) && age >= 0 && age < 15 * 60_000 && matchesIdentity(hint, row)
            && hint.root === row.gitRoot && hint.branch === row.branch && !row.gitDetached) {
          facts.set(key, { at: hint.at, lastKnown: true, value: {
            state: "ok", root: hint.root, branch: hint.branch, changed_files: hint.changed,
            ahead: hint.ahead, behind: hint.behind,
          } });
          restored = true;
        }
      }
      const ids = rowsByFolder.get(key);
      if (ids) ids.push(id);
      else rowsByFolder.set(key, [id]);
    }
    for (const key of facts.keys()) if (!rowsByFolder.has(key)) facts.delete(key);
    return restored;
  };
  const paint = (ids: Iterable<string>) => {
    for (const id of ids) {
      const row = port.row(id);
      if (row) port.patch(id, project(row, true));
    }
  };
  return {
    project,
    restore(hints: readonly GitHint[]) {
      startup.clear();
      for (const hint of hints.slice(0, GIT_ROWS)) startup.set(idOf(hint), hint);
    },
    interests(ids: readonly string[]) {
      const next = new Set<string>();
      const interests = [];
      for (const id of ids) {
        if (next.has(id)) continue;
        const row = port.row(id);
        if (!row) continue;
        next.add(id);
        interests.push({ computer: row.computer, key: row.catalogKey });
        if (next.size === GIT_ROWS) break;
      }
      for (const id of wanted) if (!next.has(id)) {
        previous.delete(id);
        if (port.row(id)) port.patch(id, undefined);
      }
      wanted = next;
      rebind();
      paint(wanted);
      return interests;
    },
    apply(updates: readonly GitOut[], membershipChanged: boolean, upserts: readonly Session[]) {
      if (!wanted.size) return;
      // Rebuild only the viewport index when a watched row could have
      // moved. Ordinary Git frames visit just the rows sharing that checkout.
      const restored = (membershipChanged || upserts.some(s => wanted.has(s.key))) && rebind();
      if (!updates.length && !membershipChanged && !restored) return;
      const changed = new Set<string>();
      let all = membershipChanged || restored;
      for (const update of updates.slice(0, 129)) {
        if (update.key === "" && update.kind === "unavailable" && update.payload?.code === "git_batch_overflow") {
          startup.clear(); facts.clear(); previous.clear(); all = true; continue;
        }
        const key = JSON.stringify([update.computer, update.key]);
        if (!rowsByFolder.has(key)) continue;
        changed.add(key);
        const value = update.kind === "state" ? update.payload?.value : undefined;
        const prior = facts.get(key);
        const code = update.kind === "unavailable" ? update.payload?.code : undefined;
        if (prior?.value.state === "ok" && (code === "git_catalog_pending" || (value && interrupted(value, prior.value)))) {
          // A missing sample does not overwrite the last observed count.
          facts.set(key, { ...prior, lastKnown: true });
        } else if (value && typeof value === "object") {
          facts.set(key, { value, at: clock() });
        } else {
          facts.delete(key);
          // A retired route can arrive after its stream has already gone.
          // Unwatching the row itself always evicts its hint in interests().
          if (!waiting.has(code ?? "") && !(code === "git_interest_retired" && !prior)) {
            for (const id of rowsByFolder.get(key)!) previous.delete(id);
          }
        }
      }
      if (all) paint(wanted);
      else for (const key of changed) paint(rowsByFolder.get(key)!);
    },
    retained: () => facts.size,
  };
}
