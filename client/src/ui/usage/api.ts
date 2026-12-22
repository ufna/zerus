import { invoke } from "@tauri-apps/api/core";
import type { Status } from "./report";

// Serialize page reads across period changes. A closed view can have at
// most one in-flight request. Do not retry commands on ambiguous outcomes.
let pending = Promise.resolve();
export function request(request: object, cancelled?: () => boolean) {
  const next = pending.then(() => {
    if (cancelled?.()) throw Error();
    return invoke<string>("token_usage", { request });
  });
  pending = next.then(
    () => {},
    () => {},
  );
  return next;
}
export async function policy(payload: object = { action: "status" }): Promise<Status> {
  return JSON.parse(await request(payload));
}

// These lanes are shared across visits, including a cancelled view's
// last in-flight calls. Reserve lane zero for the local computer.
export const remoteLanes = 4;
const pendingReads = Array.from({ length: remoteLanes + 1 }, () => Promise.resolve());
export function report(host: string, request: object, cancelled: () => boolean, lane: number) {
  const next = pendingReads[lane].then(() => {
    if (cancelled()) throw Error();
    return invoke<string>("token_report", { host, request });
  });
  pendingReads[lane] = next.then(() => {}, () => {});
  return next;
}
