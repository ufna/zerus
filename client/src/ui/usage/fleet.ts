import { providers, type Fact, type Page, type Outcome } from "./report";
const hash = /^[a-f0-9]{64}$/;
const uuid = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/;
const valid = (v: unknown) => Number.isSafeInteger(v) && Number(v) >= 0;
const cap = 262144;
type Stage = { first: Omit<Page, "rows">; groups: Map<string, Fact> };

// A failed continuation never leaks a prefix into the total. Only a
// complete route can claim its machine ID, so another alias may recover it.
export class Fleet {
  facts: Fact[] = [];
  machines = new Map<string, string>();
  private stages = new Map<string, Stage>();
  private staged = 0;

  discard(host?: string) {
    if (host === undefined) {
      this.stages.clear();
      this.staged = 0;
      return;
    }
    this.staged -= this.stages.get(host)?.groups.size ?? 0;
    this.stages.delete(host);
  }

  accept(
    raw: string,
    bins: number[],
    host: string,
    expected?: string,
    more = false,
  ): {
    state: Outcome;
    meta?: Omit<Page, "rows">;
    remaining?: number;
  } {
    try {
      const { rows, ...page }: Page = JSON.parse(raw);
      const id = page.machine_id ?? (host ? "" : "local");
      if ((id !== "local" || host) && (typeof id !== "string" || !uuid.test(id) || /^0[-0]*$/.test(id))) throw Error();
      if (expected && id !== expected) throw Error();
      if (this.machines.has(id)) {
        this.discard(host);
        return { state: "duplicate" };
      }
      if (
        !Array.isArray(rows) ||
        rows.length > 1024 ||
        !uuid.test(page.epoch) ||
        !valid(page.days) ||
        page.days < 1 ||
        page.days > 30 ||
        !valid(page.now) ||
        !valid(page.entries) ||
        typeof page.enabled !== "boolean" ||
        (page.entries && !uuid.test(page.salt ?? "")) ||
        [page.trimmed, page.first, page.last, page.since, page.evicted].some((n) => n != null && !valid(n))
      )
        throw Error();
      const stage = this.stages.get(host) ?? {
        first: { ...page, machine_id: id }, groups: new Map<string, Fact>(),
      };
      const { first, groups } = stage;
      if (id !== first.machine_id || page.epoch !== first.epoch ||
          page.salt !== first.salt || page.evicted !== first.evicted) throw Error();
      this.stages.set(host, stage);
      for (const f of rows) {
        if (
          !Array.isArray(f) ||
          f.length !== 12 ||
          !bins.includes(f[0]) ||
          f[0] === bins[bins.length - 1] ||
          typeof f[1] !== "string" ||
          !Object.hasOwn(providers, f[1]) ||
          typeof f[2] !== "string" ||
          !hash.test(f[2]) ||
          typeof f[3] !== "string" ||
          (f[3] && !hash.test(f[3])) ||
          typeof f[4] !== "string" ||
          !/^[a-zA-Z0-9_.:-]{0,96}$/.test(f[4]) ||
          f.slice(5).some((n) => n !== null && !valid(n)) ||
          (f[9] ?? 0) > (f[11] ?? 0) ||
          (f[11] ?? 0) > (f[6] ?? 0)
        )
          throw Error();
        // Pages can split a group. Keep only one row for a whole
        // bin/provider/session/account/model, even in a long report.
        const key = JSON.stringify(f.slice(0, 5));
        const prior = groups.get(key);
        if (prior) {
          for (const i of [5, 6, 7, 8, 9, 10, 11] as const) {
            const n = f[i];
            if (n == null) continue;
            const sum = (prior[i] ?? 0) + n;
            if (!valid(sum)) throw Error();
            prior[i] = sum;
          }
          continue;
        }
        if (this.facts.length + this.staged >= cap) {
          this.discard(host);
          return { state: "limit" };
        }
        f[2] = id + ":" + f[2];
        if (f[3]) f[3] = id + ":" + f[3];
        f[12] = id;
        groups.set(key, f);
        this.staged++;
      }
      const meta = { ...first, next: page.next };
      if (!page.next && !more) {
        this.machines.set(id, host);
        for (const f of groups.values()) this.facts.push(f);
        this.discard(host);
      }
      return { state: "ok", meta, remaining: this.facts.length };
    } catch {
      this.discard(host);
      return { state: "unavailable" };
    }
  }
}
