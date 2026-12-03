import { animate, usePresence, useReducedMotion } from "motion/react";
import { useEffect, useLayoutEffect, useRef } from "react";
import { motionTokens } from "../kit/motion-tokens";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { ConversationScreen } from "../thread/ConversationScreen";
import s from "./focus.module.css";

/** Where the reader grows from: the thread's row in the list. */
function rowTransform(threadId: number, host: HTMLElement): string | null {
  const row = document.querySelector<HTMLElement>(`[data-fx-row="${threadId}"]`);
  if (!row) return null;
  const r = row.getBoundingClientRect();
  const h = host.getBoundingClientRect();
  if (r.height === 0 || h.height === 0) return null;
  const sx = r.width / h.width;
  const sy = r.height / h.height;
  const tx = r.left + r.width / 2 - (h.left + h.width / 2);
  const ty = r.top - h.top;
  return `translate3d(${tx}px, ${ty}px, 0) scale(${sx}, ${sy})`;
}

/**
 * The open conversation. The row's surface grows into the reader on the
 * smooth spring while the content rises into it; Esc closes with a short,
 * clean fade. Only transform and opacity animate. J/K between threads swap
 * instantly.
 */
export function FocusReader({ threadId }: { threadId: number }) {
  const reduce = useReducedMotion();
  const [isPresent, safeToRemove] = usePresence();
  const hostRef = useRef<HTMLDivElement>(null);
  const surfaceRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const host = hostRef.current;
    const surface = surfaceRef.current;
    const content = contentRef.current;
    if (!host || !surface || !content || reduce) return;
    const from = rowTransform(threadId, host);
    const { visualDuration } = motionTokens.spring.smooth;
    if (from) {
      animate(surface, { transform: [from, "translate3d(0,0,0) scale(1, 1)"] }, motionTokens.spring.smooth);
    } else {
      animate(surface, { opacity: [0, 1], transform: ["translate3d(0,8px,0) scale(1,1)", "translate3d(0,0,0) scale(1,1)"] }, motionTokens.spring.smooth);
    }
    animate(
      content,
      { opacity: [0, 1], transform: ["translate3d(0,10px,0)", "translate3d(0,0,0)"] },
      { duration: visualDuration, delay: 0.06, ease: [...motionTokens.ease.enter] },
    );
    // Mount only: thread switches inside the reader are instant.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (isPresent) return;
    const content = contentRef.current;
    if (!content || reduce) {
      safeToRemove?.();
      return;
    }
    // Close is a short, clean fade (exits are quicker than entrances). No fold
    // back into the row: a shrinking panel left a ghost strip over the list.
    const done = animate(
      content,
      { opacity: 0, transform: "translate3d(0,6px,0)" },
      { duration: motionTokens.duration.exit, ease: [...motionTokens.ease.standard] },
    );
    void done.then(() => safeToRemove?.());
  }, [isPresent, reduce, safeToRemove]);

  return (
    <div ref={hostRef} className={s.reader} data-closing={!isPresent || undefined}>
      <div ref={surfaceRef} className={s.readerSurface} aria-hidden="true" />
      <div ref={contentRef} className={s.readerContent}>
        <ErrorBoundary resetKey={threadId}>
          <ConversationScreen threadId={threadId} />
        </ErrorBoundary>
      </div>
    </div>
  );
}
