// Hover target: the mail row under the mouse, for action shortcuts (#143).
// With the pointer resting on a row, E / ! / # / S / H / U act on that row
// instead of the keyboard cursor (a multi-selection or an open email still
// wins; see currentTargets in context.ts). Looked up at key time from the last
// pointer position, so it follows rows that the reader scrolls under a still
// mouse, and it costs nothing while the mouse moves.
//
// What is highlighted is what a key acts on (#239):
// - Moving the mouse onto a row moves the keyboard cursor there, so the row
//   under the mouse and the cursor are the same row, and the top email that
//   was selected at launch can't be archived from far away.
// - A bundle row (another tab collapsed into Important) is a target too: its
//   emails, when the bundle holds them all. A bundle with more than it shows
//   is no target, and neither falls back to the cursor: a key over a bundle
//   never acts on a different email.
// Rows that shift because mail left the list, or the list coming back after an
// open email, don't count: the row that lands under a still mouse isn't one the
// reader pointed at, and the cursor is what they see highlighted.

import { queryClient } from "../queries/client";
import type { Settings } from "../ipc/types";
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
let follow = 0;

function hoverActionsOn(): boolean {
  return queryClient.getQueryData<Settings>(["settings"])?.hoverActions !== false;
}

function onMove(e: MouseEvent) {
  // Engines replay a mousemove at the same screen point after scrolling;
  // only a real move brings the pointer back into play.
  const moved = pointer == null || pointer.sx !== e.screenX || pointer.sy !== e.screenY;
  pointer = { x: e.clientX, y: e.clientY, sx: e.screenX, sy: e.screenY };
  if (!moved) return;
  stale = false;
  if (!follow && typeof requestAnimationFrame === "function") {
    follow = requestAnimationFrame(() => {
      follow = 0;
      cursorToPointer();
    });
  }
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

/** Hover moves the keyboard cursor onto the row under the mouse, while the
 *  list is what the reader is working in: no email open, nothing checked. */
export function cursorToPointer() {
  if (!hoverActionsOn()) return;
  const target = hoverTarget();
  if (target == null || target.bundle) return;
  const ui = useUi.getState();
  if (ui.openThreadId != null || ui.selection.length > 0) return;
  const [id] = target.ids;
  const index = ui.visibleThreadIds.indexOf(id);
  if (index < 0 || ui.selectedThreadId === id) return;
  ui.selectThread(index, id);
}

let installed = false;

/** Track the pointer for hover targets (idempotent). */
export function installHoverTarget() {
  if (installed || typeof window === "undefined") return () => {};
  installed = true;
  window.addEventListener("mousemove", onMove, { passive: true });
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
    if (follow && typeof cancelAnimationFrame === "function") cancelAnimationFrame(follow);
    follow = 0;
    window.removeEventListener("mousemove", onMove);
    window.removeEventListener("wheel", onWheel);
    document.removeEventListener("mouseout", onOut);
  };
}

/** The keyboard moved the cursor, or rows moved under the pointer: the cursor
 *  is the target until the mouse moves. */
export function markPointerStale() {
  stale = true;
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

/** Test seam: pretend the pointer rests at a point. */
export function setPointerForTest(x: number | null, y = 0) {
  pointer = x == null ? null : { x, y, sx: x, sy: y };
  stale = false;
}
