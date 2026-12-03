import { useCallback, useEffect, useRef, type MouseEvent as ReactMouseEvent, type RefObject } from "react";
import type { Settings } from "../ipc/types";
import { queryClient } from "../queries/client";
import { useUi } from "../stores/ui";
import type { ListItem } from "./listItems";

/** Item index under a pointer offset `y` (px from the top of the scroll
 *  content). Uniform lists divide by the row height; lists with shorter group
 *  headers walk their item sizes. */
export type IndexAtOffset = (y: number, items: ListItem[]) => number;

/** Index of the item covering offset `y`, given each item's height. */
export function indexAtOffset(y: number, items: ListItem[], sizeOf: (item: ListItem) => number): number {
  let top = 0;
  for (let i = 0; i < items.length; i++) {
    top += sizeOf(items[i]);
    if (y < top) return i;
  }
  return Math.max(0, items.length - 1);
}

/** Thread ids of the items between `a` and `b`, both included. */
export function sweptThreadIds(items: ListItem[], a: number, b: number): number[] {
  return items
    .slice(Math.min(a, b), Math.max(a, b) + 1)
    .flatMap((it) => (it.kind === "thread" ? [it.thread.id] : []));
}

/**
 * Press-and-drag range selection for a virtualized mail list, shared by the
 * classic list and the Focus list. Pressing a row and dragging up or down
 * selects every thread between the start row and the pointer, on top of what
 * was already selected. A press that never moves stays a plain click (opens
 * the thread); a gutter/checkbox press toggles its row instead. After a real
 * sweep the trailing click is swallowed, so releasing on the start row does
 * not also open it. Virtualization unmounts off-screen rows, so the row under
 * the pointer comes from pointer Y against the scroll container, not from
 * per-row events.
 */
export function useRowSweep(
  scrollRef: RefObject<HTMLElement | null>,
  itemsRef: RefObject<ListItem[]>,
  indexAt: IndexAtOffset,
) {
  const indexAtRef = useRef(indexAt);
  indexAtRef.current = indexAt;
  const cleanupRef = useRef<(() => void) | null>(null);
  useEffect(() => () => cleanupRef.current?.(), []);

  const beginSweep = useCallback(
    (id: number, toggleOnTap: boolean) => {
      cleanupRef.current?.();
      const el = scrollRef.current;
      const drag = { startId: id, base: useUi.getState().selection, moved: false };
      useUi.getState().set({ selectAnchorId: id });
      el?.classList.add("select-none");

      const onMove = (ev: MouseEvent) => {
        const list = itemsRef.current ?? [];
        const startIdx = list.findIndex((it) => it.kind === "thread" && it.thread.id === drag.startId);
        if (startIdx < 0 || !el) return;
        const r = el.getBoundingClientRect();
        const y = ev.clientY - r.top + el.scrollTop;
        const cur = Math.max(0, Math.min(indexAtRef.current(y, list), list.length - 1));
        // Drag to select is a setting: off, a press stays a click or a tap.
        if (queryClient.getQueryData<Settings>(["settings"])?.dragSelect === false) return;
        if (cur !== startIdx) drag.moved = true;
        // Until the pointer leaves the start row this is still a click.
        if (!drag.moved) return;
        useUi.getState().setSelection([...drag.base, ...sweptThreadIds(list, startIdx, cur)]);
      };

      const stop = () => {
        el?.classList.remove("select-none");
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        cleanupRef.current = null;
      };

      const onUp = () => {
        stop();
        if (drag.moved) {
          // A real sweep happened: swallow the trailing click so releasing back
          // on the start row doesn't also open it. Self-removes if no click follows.
          const swallow = (ev: MouseEvent) => {
            ev.stopPropagation();
            ev.preventDefault();
            window.removeEventListener("click", swallow, true);
          };
          window.addEventListener("click", swallow, true);
          setTimeout(() => window.removeEventListener("click", swallow, true), 0);
        } else if (toggleOnTap) {
          // A press with no movement in the gutter is a plain checkbox click.
          useUi.getState().toggleSelect(drag.startId);
        }
      };

      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
      cleanupRef.current = stop;
    },
    [scrollRef, itemsRef],
  );

  /** Gutter / checkbox press: sweep, or toggle this one row on a no-move tap. */
  const onGutterDown = useCallback((id: number) => beginSweep(id, true), [beginSweep]);

  /** Row-body press: drag over names and subjects to sweep a range. Modifier
   *  presses fall through to the click handler (Shift range, Cmd/Ctrl toggle);
   *  presses on the row's own buttons (quick actions) are theirs. */
  const onRowDown = useCallback(
    (id: number, e: ReactMouseEvent) => {
      if (e.button !== 0 || e.shiftKey || e.metaKey || e.ctrlKey) return;
      const hit = e.target instanceof Element ? e.target.closest("button, a, input") : null;
      if (hit && hit !== e.currentTarget && e.currentTarget.contains(hit)) return;
      beginSweep(id, false);
    },
    [beginSweep],
  );

  return { beginSweep, onGutterDown, onRowDown };
}
