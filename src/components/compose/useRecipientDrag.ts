import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import type { Address } from "../../ipc/types";
import type { RecipientSlot } from "../../lib/recipients";

/** Pointer travel before a press on a chip counts as a drag. */
const THRESHOLD_PX = 4;

export interface RecipientDrag {
  address: Address;
  from: RecipientSlot;
  /** The field under the pointer, if it can take the drop. */
  over: RecipientSlot | null;
  x: number;
  y: number;
}

function slotAt(x: number, y: number): RecipientSlot | null {
  const el = document.elementFromPoint(x, y)?.closest("[data-recipient-slot]");
  return (el?.getAttribute("data-recipient-slot") as RecipientSlot | null) ?? null;
}

/**
 * Drag recipient chips between fields. Built on pointer events: Tauri's native
 * drag and drop handler (used for attaching files) can swallow HTML5 drag
 * events inside the webview.
 */
export function useRecipientDrag(onMove: (email: string, from: RecipientSlot, to: RecipientSlot) => void) {
  const [drag, setDrag] = useState<RecipientDrag | null>(null);
  const onMoveRef = useRef(onMove);
  onMoveRef.current = onMove;
  const stop = useRef<(() => void) | null>(null);

  useEffect(() => () => stop.current?.(), []);

  const start = (e: ReactPointerEvent, address: Address, from: RecipientSlot) => {
    // Touch keeps scrolling; presses on the remove button stay clicks.
    if (e.button !== 0 || e.pointerType === "touch") return;
    if ((e.target as Element).closest("button")) return;
    // No text selection, and the focused input keeps its half-typed text.
    e.preventDefault();
    stop.current?.();

    const { pointerId, clientX: startX, clientY: startY } = e;
    let active = false;

    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      if (!active && Math.hypot(ev.clientX - startX, ev.clientY - startY) < THRESHOLD_PX) return;
      active = true;
      document.body.style.cursor = "grabbing";
      const over = slotAt(ev.clientX, ev.clientY);
      setDrag({ address, from, over: over === from ? null : over, x: ev.clientX, y: ev.clientY });
    };
    const end = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", key, true);
      window.removeEventListener("blur", end);
      if (active) document.body.style.cursor = "";
      stop.current = null;
      setDrag(null);
    };
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      const target = active ? slotAt(ev.clientX, ev.clientY) : null;
      end();
      if (target && target !== from) onMoveRef.current(address.email, from, target);
    };
    const cancel = (ev: PointerEvent) => {
      if (ev.pointerId === pointerId) end();
    };
    const key = (ev: KeyboardEvent) => {
      if (ev.key !== "Escape" || !active) return;
      // Cancel the drag only; Escape must not also close the composer.
      ev.preventDefault();
      ev.stopPropagation();
      end();
    };

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", key, true);
    window.addEventListener("blur", end);
    stop.current = end;
  };

  return { drag, start };
}
