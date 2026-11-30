import { useCallback, type RefObject } from "react";

/**
 * Exit animations for the classic overlays (Modal, Popover, Sidebar, Toasts).
 *
 * Those components unmount the moment their store flag flips, which keeps
 * keyboard handling instant but leaves no frame to animate out. Pass one of
 * these as a `ref`: when React detaches the node, a copy of it is put back in
 * the same spot, marked `data-co-leaving` (app.css plays the exit), and
 * removed once its animations finish. The copy is inert and hidden from
 * assistive tech, and React never sees it, so state, focus and the esc-stack
 * behave exactly as before.
 *
 * Skipped when the user prefers reduced motion, and for nodes holding an
 * iframe, canvas or video (a copy would reload or come out blank).
 */

type Options = {
  /** A newly mounted overlay cancels any copy still leaving, so swapping
   *  one overlay for another (palette -> label picker) never stacks two. */
  exclusive: boolean;
};

const leaving = new Set<HTMLElement>();
let mounts = 0;

function reducedMotion(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** cloneNode resets scroll positions. Read them while the node is still
 *  attached and return a function that puts them back on the copy. */
function keepScroll(from: Element, to: Element): () => void {
  const src = [from, ...from.querySelectorAll("*")];
  const dst = [to, ...to.querySelectorAll("*")];
  const moves: [Element, number, number][] = [];
  src.forEach((a, i) => {
    if (a.scrollTop || a.scrollLeft) moves.push([dst[i], a.scrollTop, a.scrollLeft]);
  });
  return () => {
    for (const [n, top, left] of moves) {
      n.scrollTop = top;
      n.scrollLeft = left;
    }
  };
}

function play(el: HTMLElement, { exclusive }: Options) {
  const parent = el.parentNode;
  if (!parent || reducedMotion() || el.querySelector("iframe, canvas, video")) return;
  const next = el.nextSibling;
  const mountsAtClose = mounts;
  const copy = el.cloneNode(true) as HTMLElement;
  copy.removeAttribute("id");
  for (const n of copy.querySelectorAll("[id]")) n.removeAttribute("id");
  copy.setAttribute("aria-hidden", "true");
  copy.setAttribute("data-co-leaving", "");
  copy.inert = true;
  const restoreScroll = keepScroll(el, copy);

  // Wait out the commit: StrictMode's simulated detach leaves the node in
  // place (nothing to animate), and a new overlay mounting in the same
  // commit replaces this one outright.
  queueMicrotask(() => {
    if (el.isConnected || !parent.isConnected) return;
    if (exclusive && mounts !== mountsAtClose) return;
    parent.insertBefore(copy, next && next.parentNode === parent ? next : null);
    if (exclusive) leaving.add(copy);
    restoreScroll();
    const done = () => {
      leaving.delete(copy);
      copy.remove();
    };
    const animations = copy.getAnimations({ subtree: true });
    if (animations.length === 0) return done();
    Promise.all(animations.map((a) => a.finished)).then(done, done);
    // Backstop in case an animation never settles (tab hidden mid-exit).
    setTimeout(done, 1500);
  });
}

function exitRef(options: Options) {
  return (el: HTMLElement | null) => {
    if (!el) return;
    if (options.exclusive) {
      mounts++;
      for (const copy of leaving) copy.remove();
      leaving.clear();
    }
    return () => play(el, options);
  };
}

/** For modals, menus and the drawer sidebar. */
export const overlayExit = exitRef({ exclusive: true });
/** For toasts, which leave independently of each other and of overlays. */
export const toastExit = exitRef({ exclusive: false });

/** `overlayExit` for a node that also keeps its own ref (positioning, focus). */
export function useOverlayExit<T extends HTMLElement>(ref: RefObject<T | null>) {
  return useCallback(
    (el: T | null) => {
      ref.current = el;
      const cleanup = overlayExit(el);
      return () => {
        ref.current = null;
        cleanup?.();
      };
    },
    [ref],
  );
}
