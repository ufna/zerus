import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";

// Keep the page containing the previous first card across a size change.
// On a return visit the ordering may have changed, so restore by key once
// the existing feed has items. Paging never requests another snapshot.
export function previewPage<T>(
  items: Accessor<readonly T[]>, key: (item: T) => string, size: Accessor<number>,
  saved: { offset: number; first?: string },
) {
  let first = saved.first;
  const [offset, setOffset] = createSignal(saved.offset);
  const count = createMemo(() => items().length);
  const align = (index: number) => Math.floor(Math.min(index, Math.max(0, count() - 1)) / size()) * size();
  const start = createMemo(() => align(offset()));
  const visible = createMemo(() => items().slice(start(), start() + size()));
  function move(index: number) {
    first = undefined;
    setOffset(align(index));
  }
  createEffect(on([size, count], () => {
    if (!count()) return;
    const index = first === undefined ? -1 : items().findIndex(item => key(item) === first);
    move(index < 0 ? start() : index);
  }));
  onCleanup(() => {
    if (!count()) return;
    saved.offset = start();
    saved.first = key(items()[start()]);
  });
  return { size, start, visible, move };
}
