// Count new row elements after the launch first becomes visible. Moving an
// existing element during a reorder should not count as another mount.
export function watchRows(scroll: Element, selected: string, groupOf: (key: string) => string, onSample?: () => void) {
  const seen = new WeakSet(scroll.querySelectorAll(".vrow"));
  let mounted = 0;
  const observer = new MutationObserver(records => {
    for (const record of records) for (const node of record.addedNodes) {
      if (node instanceof Element && node.classList.contains("vrow") && !seen.has(node)) {
        seen.add(node);
        mounted++;
      }
    }
  });
  observer.observe(scroll, { childList: true, subtree: true });
  // Count changes to visible card identities separately from overscan mounts.
  // Keep only the preceding frame. Skip the selected card itself.
  const stats = { frames: 0, missing: 0, changed: 0, entered: 0, otherProject: 0, moved: 0 };
  let previous: string[] | undefined;
  let firstY: number | undefined;
  let raf: number;
  const sample = () => {
    raf = requestAnimationFrame(sample);
    if (document.hidden) return;
    const bounds = scroll.getBoundingClientRect();
    const visible = [];
    let found = false;
    for (const card of scroll.querySelectorAll<HTMLElement>('.vrow[data-type="card"]')) {
      const { top, bottom } = card.getBoundingClientRect();
      const key = card.dataset.key;
      if (!key || bottom <= bounds.top || top >= bounds.bottom || bottom <= top) continue;
      if (key === selected) {
        found = true;
        const y = top - bounds.top;
        firstY ??= y;
        if (Math.abs(y - firstY) > 1) stats.moved++;
      } else visible.push({ top, key });
    }
    onSample?.();
    stats.frames++;
    if (!found) stats.missing++;
    const keys = visible.sort((a, b) => a.top - b.top).map(row => row.key);
    const before = previous;
    if (before && (before.length !== keys.length || keys.some((key, i) => before[i] !== key))) {
      stats.changed++;
      for (const key of keys) if (!before.includes(key)) {
        stats.entered++;
        if (groupOf(key) !== groupOf(selected)) stats.otherProject++;
      }
    }
    previous = keys;
  };
  sample();
  return { count: () => mounted, finish() {
    observer.disconnect();
    cancelAnimationFrame(raf);
    return stats;
  } };
}
