import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "../bridge";
import { tr } from "../i18n";
import { visitCandidates } from "./catalog";
import { openSession } from "./desk";
import { setLinkedPosition } from "./linkedPosition";
import { machineCards } from "./machines";
import { clearSearchPreview } from "./searchSelection";
import { toast } from "./notices";

const encoder = new TextEncoder();
async function fingerprint(...parts: string[]) {
  const digest = await crypto.subtle.digest("SHA-256", encoder.encode(parts.join("\0")));
  return Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, "0")).join("");
}

export function parseVisit(token: string) {
  const match = /^v1\.([a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12})\.([a-f0-9]{32})(?:\.([1-9][0-9]{0,15})\.([a-f0-9]{16}))?$/.exec(token);
  if (!match || match[0] !== token || (match[3] && !Number.isSafeInteger(Number(match[3])))) return;
  return { session: match[1], identity: match[2], seq: match[3] ? Number(match[3]) : undefined, run: match[4] };
}

type Visit = NonNullable<ReturnType<typeof parseVisit>>;
export async function resolveVisit(visit: Visit) {
  for (const [computer, card] of Object.entries(machineCards)) {
    const machine = card.machine_id;
    if (!machine || !card.ok) continue;
    const rows = visitCandidates(computer, visit.session);
    for (const row of rows) {
      const conversation = row.conversationId, run = row.runId;
      if (!conversation || !run || conversation.includes("\0")) continue;
      if (!(await fingerprint(machine, visit.session, conversation)).startsWith(visit.identity)) continue;
      const seq = visit.seq && (await fingerprint(run)).startsWith(visit.run) ? visit.seq : undefined;
      // A catalog update can replace a row while WebCrypto yields.
      const current = visitCandidates(computer, visit.session).filter(item => item.conversationId === conversation);
      if (current.length !== 1 || current[0] !== row || row.runId !== run
        || !machineCards[computer]?.ok || machineCards[computer].machine_id !== machine) return;
      return { row, conversation, run, seq };
    }
  }
}

export function startSessionLinks() {
  if (!inTauri()) return () => {};
  let stopped = false, reading = false, again = false, generation = 0;
  let retry: ReturnType<typeof setTimeout> | undefined, release: (() => void) | undefined;
  const unavailable = () => toast("Zerus", tr("This session is unavailable. Check the connection to its computer."), "warn");

  function visit(token: string) {
    const ref = parseVisit(token);
    const serial = ++generation, deadline = Date.now() + 12000;
    clearTimeout(retry);
    setLinkedPosition(undefined);
    if (!ref) return;
    async function attempt(target: Visit) {
      const match = await resolveVisit(target);
      if (stopped || serial !== generation) return;
      if (!match) {
        if (Date.now() < deadline) retry = setTimeout(() => void attempt(target).catch(unavailable), 200);
        else unavailable();
        return;
      }
      const { row, conversation, run, seq } = match;
      clearSearchPreview();
      openSession({computer: row.computer, key: row.catalogKey, attention: true, preserveFilters: true});
      if (seq) setLinkedPosition({key: row.key, run, conversation, seq, expires: Date.now()+15000});
    }
    void attempt(ref).catch(unavailable);
  }

  async function drain() {
    if (stopped) return;
    if (reading) { again = true; return; }
    reading = true;
    try {
      do {
        again = false;
        const token = await invoke<string | null>("take_session_link");
        if (!stopped && token) visit(token);
      } while (!stopped && again);
    } catch { /* Older hosts have no session activation. */ }
    finally { reading = false; }
  }
  void listen("session-link-requested", () => void drain()).then(off => {
    if (stopped) { off(); return; }
    release = off;
    void drain();
  }).catch(() => {});
  return () => { stopped = true; clearTimeout(retry); release?.(); };
}
