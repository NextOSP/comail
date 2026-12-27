/** Room left between the caret and the edge of what is visible. */
const GAP = 12;

/** How far to scroll so that a line from `top` to `bottom` is inside the
 *  visible part, from `viewTop` to `viewBottom`. 0 when it already is. */
export function scrollToShow(top: number, bottom: number, viewTop: number, viewBottom: number): number {
  if (bottom + GAP > viewBottom) {
    // A field taller than the visible part shows its start.
    return Math.min(bottom + GAP - viewBottom, Math.max(0, top - GAP - viewTop));
  }
  return top - GAP < viewTop ? top - GAP - viewTop : 0;
}

function caretRect(field: HTMLElement): DOMRect {
  const selection = window.getSelection();
  if (field.isContentEditable && selection?.rangeCount && field.contains(selection.focusNode)) {
    const range = selection.getRangeAt(0).cloneRange();
    range.collapse(false);
    const rect = [...range.getClientRects()].pop();
    if (rect) return rect;
    // An empty line has no text to measure, so its element is.
    const { endContainer: node, endOffset } = range;
    const line = node.childNodes[endOffset] ?? node.childNodes[endOffset - 1] ?? node;
    const element = line instanceof Element ? line : line.parentElement;
    if (element && element !== field) return element.getBoundingClientRect();
  }
  return field.getBoundingClientRect();
}

function scrollerOf(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p; p = p.parentElement) {
    if (p.scrollHeight > p.clientHeight && /auto|scroll/.test(getComputedStyle(p).overflowY)) return p;
  }
  return null;
}

/** While the person types in a composer, keep the line they are on in view. The
 *  web view does this by itself only up to the window's edge, and lines then
 *  disappear under the bar that floats there. Returns the way to stop. */
export function keepCaretInView(): () => void {
  let frame = 0;
  const onInput = (event: Event) => {
    const field = event.target;
    if (!(field instanceof HTMLElement) || !field.closest(".co-composer")) return;
    cancelAnimationFrame(frame);
    // After the text is laid out.
    frame = requestAnimationFrame(() => {
      const scroller = scrollerOf(field);
      if (!scroller) return;
      const view = scroller.getBoundingClientRect();
      const covered = parseFloat(getComputedStyle(scroller).scrollPaddingBottom) || 0;
      const caret = caretRect(field);
      scroller.scrollTop += scrollToShow(caret.top, caret.bottom, view.top, view.bottom - covered);
    });
  };
  document.addEventListener("input", onInput);
  return () => {
    cancelAnimationFrame(frame);
    document.removeEventListener("input", onInput);
  };
}
