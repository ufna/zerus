import type { Batch, RowOut } from "../types";

// Only the live-status benchmark enables this. The pump has one pull in
// flight. Hold a batch reference only during synchronous store application.
export class LiveBatch {
  private received = 0;
  private decoded = 0;
  private applying?: { batch: Batch; start: number };
  private batches = 0;
  private rows = 0;
  private decodeMs = 0;
  private waitMs = 0;
  private applyMs = 0;
  private longestMs = 0;
  private long = 0;

  receive() { this.received = Date.now(); }
  decode() { this.decoded = Date.now(); }
  begin(batch: Batch) { this.applying = { batch, start: Date.now() }; }
  end() {
    if (!this.applying) return;
    const { batch, start } = this.applying;
    this.applying = undefined;
    const rows = batch.upserts.length + batch.replaces.reduce((n, r) => n + r.rows.length, 0);
    if (!rows) return;
    const elapsed = Math.max(0, Date.now() - start);
    this.rows += rows;
    this.batches++;
    if (this.received > 0 && this.received <= this.decoded && this.decoded <= start) {
      this.decodeMs += this.decoded - this.received;
      this.waitMs += start - this.decoded;
    }
    this.applyMs += elapsed;
    this.longestMs = Math.max(this.longestMs, elapsed);
    if (elapsed > 50) this.long++;
  }

  totals() {
    return { batches: this.batches, rows: this.rows, decodeMs: this.decodeMs, waitMs: this.waitMs,
      applyMs: this.applyMs, longestMs: this.longestMs, long: this.long };
  }

  observation(id: string) {
    if (!this.applying || !this.received || this.decoded < this.received) return;
    const { batch, start } = this.applying;
    const matches = (row: RowOut) => row.computer + "\n" + row.key === id;
    if (!batch.upserts.some(matches) && !batch.replaces.some(r => r.rows.some(matches))) return;
    return { received: this.received, decoded: this.decoded, applying: start };
  }
}

export let liveBatch: LiveBatch | undefined;
export function timeLiveBatches() { return liveBatch = new LiveBatch(); }
