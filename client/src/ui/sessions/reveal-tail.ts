import { OVERSCAN } from "./list-viewport";
import type { Row } from "./group-rows";
import { ROW_HEIGHT, type ListLayout } from "./list-layout";

const LIMIT = 24;
const plain = (r: Row | undefined, computer: string) => r?.type === "card" && !r.compactRow &&
  !r.parentKey && !r.team && !r.group && !r.expandable && r.session.computer === computer;

/** Remember only identities, never a page of sessions or a measured layout.
 * The selected project must have an expanded neighbour in the viewport. */
export function revealTail(layout: ListLayout, parts: Row[][], index: number, top: number) {
  const target = layout.rowAt(parts, index);
  if (target?.type !== "card") return;
  const computer = target.session.computer;
  for (let h = index - 1; h > 0 && index - h <= LIMIT && layout.start(h) > top; h--) {
    const header = layout.rowAt(parts, h);
    if (header?.type !== "header") {
      if (!plain(header, computer)) return;
      continue;
    }
    const size = Math.ceil((layout.start(h) - top) / ROW_HEIGHT.card) + OVERSCAN;
    if (size > LIMIT || h < size || header.collapsed) return;
    const ids: string[] = [];
    for (let i = h - size; i < h; i++) {
      const row = layout.rowAt(parts, i);
      if (!row || !plain(row, computer)) return;
      ids.push(row.id);
    }
    return { key: target.id, computer, header: header.id, ids };
  }
}

export type RevealTail = NonNullable<ReturnType<typeof revealTail>>;

/** Project blocks are already sorted by rank. Gaps *before* the original
 * tail can fill at the same time as pages arrive after it. Find the first
 * held card by rank, then verify every identity against the current rows.
 * Only blocks at the cut need slicing. */
export function keepTail(parts: Row[][], tail: RevealTail, project: string, rank: number,
                         rankOf: (key: string) => number) {
  const start = parts.findIndex(block => block[0]?.id === "h:" + project);
  if (start < 0) return;
  const heading = parts[start][0];
  if (heading.type !== "header" || heading.collapsed) return;
  const next = parts.slice(0, start + 1);
  const held: Row[] = [];
  let count = 0;
  for (let p = start + 1; p < parts.length; p++) {
    const block = parts[p];
    if (!block.length) continue;
    if (block[0].type === "header") {
      if (block[0].id !== tail.header || block[0].collapsed || held.length !== tail.ids.length) return;
      next.push(held);
      for (let i = p; i < parts.length; i++) next.push(parts[i]);
      return { parts: next, count };
    }
    count += block.length;
    if (held.length === tail.ids.length || (!held.length && rankOf(block[block.length - 1].id) < rank)) {
      next.push(block);
      continue;
    }
    // A flat project block contains at most 256 cards.
    const from = held.length ? 0 : block.findIndex(row => row.id === tail.ids[0]);
    if (from < 0) return;
    if (from) next.push(block.slice(0, from));
    let i = from;
    while (i < block.length && held.length < tail.ids.length) {
      const row = block[i++];
      if (row.id !== tail.ids[held.length] || !plain(row, tail.computer)) return;
      held.push(row);
    }
    if (i < block.length) next.push(block.slice(i));
  }
}
