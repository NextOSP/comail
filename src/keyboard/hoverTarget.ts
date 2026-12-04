// Hover target: the mail row under the mouse, for action shortcuts (#143).
// With the pointer resting on a row, E / ! / # / S / H / U act on that row
// instead of the keyboard cursor (a multi-selection or an open email still
// wins; see currentTargets in context.ts). Looked up at key time from the last
// pointer position, so it follows rows that scroll under a still mouse, and
// it costs nothing while the mouse moves. Rows that shift because mail left
// the list, or the list coming back after an open email, don't count: the row
// that lands under a still mouse isn't one the reader pointed at, and the
// cursor is what they see highlighted.

import { useUi } from "../stores/ui";

/** Mail rows carry `data-thread-row={threadId}` (classic and Focus lists). */
export const THREAD_ROW_ATTR = "data-thread-row";

let pointer: { x: number; y: number; sx: number; sy: number } | null = null;
/** Set when the keyboard moves the cursor: until the mouse really moves
 *  again, a row that merely sits under the idle pointer is not a target. */
let stale = false;

function onMove(e: MouseEvent) {
  // Engines replay a mousemove at the same screen point after scrolling;
  // only a real move brings the pointer back into play.
  const moved = pointer == null || pointer.sx !== e.screenX || pointer.sy !== e.screenY;
  pointer = { x: e.clientX, y: e.clientY, sx: e.screenX, sy: e.screenY };
  if (moved) stale = false;
}

function onOut(e: MouseEvent) {
  // Left the window.
  if (e.relatedTarget == null) pointer = null;
}

let installed = false;

/** Track the pointer for hover targets (idempotent). */
export function installHoverTarget() {
  if (installed || typeof window === "undefined") return () => {};
  installed = true;
  window.addEventListener("mousemove", onMove, { passive: true });
  document.addEventListener("mouseout", onOut);
  // Back from an open email: the pointer was on the email, not on a row.
  const unsubscribe = useUi.subscribe((state, prev) => {
    if (prev.openThreadId != null && state.openThreadId == null) stale = true;
  });
  return () => {
    installed = false;
    pointer = null;
    unsubscribe();
    window.removeEventListener("mousemove", onMove);
    document.removeEventListener("mouseout", onOut);
  };
}

/** The keyboard moved the cursor, or rows moved under the pointer: the cursor
 *  is the target until the mouse moves. */
export function markPointerStale() {
  stale = true;
}

/** Id of the mail row under the mouse, or null (no pointer, the keyboard took
 *  over, or the pointer is not over a row). */
export function hoveredThreadId(): number | null {
  if (pointer == null || stale || typeof document === "undefined" || typeof document.elementFromPoint !== "function") {
    return null;
  }
  const row = document.elementFromPoint(pointer.x, pointer.y)?.closest(`[${THREAD_ROW_ATTR}]`);
  const id = Number(row?.getAttribute(THREAD_ROW_ATTR));
  return row && Number.isFinite(id) ? id : null;
}

/** Test seam: pretend the pointer rests at a point. */
export function setPointerForTest(x: number | null, y = 0) {
  pointer = x == null ? null : { x, y, sx: x, sy: y };
  stale = false;
}
