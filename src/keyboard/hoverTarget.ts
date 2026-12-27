// Hover target: the mail row under the mouse, for action shortcuts (#143).
// With the pointer resting on a row, E / ! / # / S / H / U act on that row
// instead of the keyboard cursor (a multi-selection or an open email still
// wins; see currentTargets in context.ts). Looked up at key time from the last
// pointer position, so it follows rows that the reader scrolls under a still
// mouse, and it costs nothing while the mouse moves.
//
// The mouse never selects by moving: the keyboard cursor stays where a click
// or a key put it. (It used to follow the mouse, and near the bottom of the
// list each move then scrolled the next row under the mouse.)
//
// A bundle row (another tab collapsed into Important) is a target too (#239):
// its emails, when the bundle holds them all. A bundle with more than it shows
// is no target, and neither falls back to the cursor: a key over a bundle
// never acts on a different email.
// Rows that shift because mail left the list, or the list coming back after an
// open email, don't count: the row that lands under a still mouse isn't one the
// reader pointed at, and the cursor is what they see highlighted.

import { useUi } from "../stores/ui";

/** Mail rows carry `data-thread-row={threadId}` (classic and Focus lists). */
export const THREAD_ROW_ATTR = "data-thread-row";
/** Bundle rows carry `data-bundle-threads="1,2,3"`: their emails, or "" when
 *  the bundle has more than it loaded. */
export const BUNDLE_ROW_ATTR = "data-bundle-threads";

/** The bundle attribute's value for a bundle row. */
export function bundleRowTargets(bundle: { threads: { id: number }[]; hasMore: boolean }): string {
  return bundle.hasMore ? "" : bundle.threads.map((t) => t.id).join(",");
}

let pointer: { x: number; y: number; sx: number; sy: number } | null = null;
/** Set when the keyboard moves the cursor: until the mouse really moves
 *  again, a row that merely sits under the idle pointer is not a target. */
let stale = false;
/** The email whose row the mouse last pressed, until the keyboard moves on. */
let pressed: number | null = null;

function onMove(e: MouseEvent) {
  // Engines replay a mousemove at the same screen point after scrolling;
  // only a real move brings the pointer back into play.
  const moved = pointer == null || pointer.sx !== e.screenX || pointer.sy !== e.screenY;
  pointer = { x: e.clientX, y: e.clientY, sx: e.screenX, sy: e.screenY };
  if (moved) stale = false;
}

function onPress(e: MouseEvent) {
  const row = e.target instanceof Element ? e.target.closest(`[${THREAD_ROW_ATTR}]`) : null;
  pressed = row ? Number(row.getAttribute(THREAD_ROW_ATTR)) : null;
}

/** The reader scrolled the list: the row they bring under the mouse is one
 *  they chose, so it is the target again (the cursor may be out of sight). */
function onWheel() {
  if (pointer != null) stale = false;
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
  window.addEventListener("mousedown", onPress, { capture: true, passive: true });
  window.addEventListener("wheel", onWheel, { passive: true });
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
    window.removeEventListener("mousedown", onPress, { capture: true });
    window.removeEventListener("wheel", onWheel);
    document.removeEventListener("mouseout", onOut);
  };
}

/** The keyboard moved the cursor, or rows moved under the pointer: the cursor
 *  is the target until the mouse moves. */
export function markPointerStale() {
  stale = true;
  pressed = null;
}

/** What is under the mouse: one mail row, or a bundle row and its emails
 *  (none when the bundle has more than it shows). Null when there is no
 *  pointer, the keyboard took over, or the pointer is over neither. */
export function hoverTarget(): { ids: number[]; bundle: boolean } | null {
  if (pointer == null || stale || typeof document === "undefined" || typeof document.elementFromPoint !== "function") {
    return null;
  }
  const el = document.elementFromPoint(pointer.x, pointer.y);
  const row = el?.closest(`[${THREAD_ROW_ATTR}]`);
  if (row) {
    const id = Number(row.getAttribute(THREAD_ROW_ATTR));
    return Number.isFinite(id) ? { ids: [id], bundle: false } : null;
  }
  const bundle = el?.closest(`[${BUNDLE_ROW_ATTR}]`);
  if (bundle) {
    const ids = (bundle.getAttribute(BUNDLE_ROW_ATTR) ?? "")
      .split(",")
      .map(Number)
      .filter((n) => Number.isFinite(n) && n > 0);
    return { ids, bundle: true };
  }
  return null;
}

/** Whether this email became the cursor through a click or right-click on its
 *  row: it's in sight already, so the list must not scroll it elsewhere. */
export function wasPressed(threadId: number): boolean {
  return pressed === threadId;
}

/** Test seam: pretend the pointer rests at a point. */
export function setPointerForTest(x: number | null, y = 0) {
  pointer = x == null ? null : { x, y, sx: x, sy: y };
  stale = false;
}
