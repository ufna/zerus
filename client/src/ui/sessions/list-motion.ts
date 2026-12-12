import { motionReduced } from "../motion";

const DURATION = 180;
const rendered = (root: HTMLElement) => root.querySelectorAll<HTMLElement>(":scope > .sp-rows > .vrow[data-key]");
type Animate = (element: Element, from: Keyframe, to: Keyframe, start: number, duration: number) => Animation;

/** Only the mounted viewport participates. Catalog rows, selection and the scroll range are committed immediately. */
export function listMotion(animate: Animate) {
  let version = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const animations: Animation[] = [];
  let exitLayer: HTMLElement | undefined;
  const clear = () => {
    clearTimeout(timer);
    for (const animation of animations.splice(0)) animation.cancel();
    exitLayer?.remove();
    exitLayer = undefined;
  };
  const cancel = () => { version++; clear(); };

  function prepare(root: HTMLElement, previous: ReadonlyMap<string, number>, next: ReadonlyMap<string, number>) {
    if (motionReduced() || typeof root.animate !== "function" || !root.clientHeight) {
      cancel();
      return;
    }
    const viewport = root.getBoundingClientRect();
    const focused = document.activeElement;
    const before = new Map<string, { top: number; opacity: number }>();
    const removed: { copy: HTMLElement; rect: DOMRect; opacity: number }[] = [];
    for (const row of rendered(root)) {
      const rect = row.getBoundingClientRect(), key = row.dataset.key!;
      const opacity = Number(getComputedStyle(row).opacity);
      if (next.has(key)) before.set(key, { top: rect.top, opacity });
      else if (opacity > .01 && rect.bottom > viewport.top && rect.top < viewport.bottom) {
        const copy = row.cloneNode(true) as HTMLElement;
        copy.removeAttribute("data-key");
        copy.removeAttribute("role");
        copy.setAttribute("aria-hidden", "true");
        copy.inert = true;
        copy.classList.add("sp-exiting-row");
        copy.querySelectorAll("[id]").forEach((el) => el.removeAttribute("id"));
        removed.push({ copy, rect, opacity });
      }
    }
    // Sample the current glide before cancelling it. A new change continues
    // from the visible positions, including when two batches arrive close together.
    cancel();
    const current = version;
    return () => {
      if (current !== version || !root.isConnected || motionReduced()) return;
      if (focused instanceof HTMLElement && root.contains(focused) && document.activeElement === document.body) {
        focused.focus({ preventScroll: true });
      }
      const viewport = root.getBoundingClientRect();
      for (const row of rendered(root)) {
        const key = row.dataset.key!, old = before.get(key);
        const rect = row.getBoundingClientRect();
        if (old) {
          const dy = old.top - rect.top;
          if (old.opacity < 1) {
            animations.push(animate(row, { translate: `0 ${dy}px`, opacity: old.opacity }, { translate: "none", opacity: 1 }, 0, DURATION));
          } else if (Math.abs(dy) > .5) {
            animations.push(animate(row, { translate: `0 ${dy}px` }, { translate: "none" }, 0, DURATION));
          }
        } else if (!previous.has(key) && rect.bottom > viewport.top && rect.top < viewport.bottom) {
          animations.push(animate(row, { opacity: 0, translate: "0 -5px" }, { opacity: 1, translate: "none" }, 0, DURATION));
        }
      }
      if (removed.length) {
        // Clip the exit copies to the viewport so they cannot extend the scroll range.
        exitLayer = document.createElement("div");
        exitLayer.className = "sp-exit-layer";
        exitLayer.style.top = `${root.scrollTop}px`;
        exitLayer.style.height = `${root.clientHeight}px`;
        root.append(exitLayer);
        for (const { copy, rect, opacity } of removed) {
          Object.assign(copy.style, {
            top: `${rect.top - viewport.top}px`, left: `${rect.left - viewport.left}px`,
            width: `${rect.width}px`, height: `${rect.height}px`, right: "auto", transform: "none",
          });
          exitLayer.append(copy);
          animations.push(animate(copy, { opacity }, { opacity: 0, translate: "0 -5px" }, 0, DURATION));
        }
      }
      if (animations.length) timer = setTimeout(clear, DURATION + 40);
    };
  }

  return { prepare, cancel };
}
