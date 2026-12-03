import { animate, usePresence, useReducedMotion, type AnimationPlaybackControls } from "motion/react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useFocusOpenMotion } from "../../lib/betaUi";
import { useThread } from "../../queries/hooks";
import { motionTokens } from "../kit/motion-tokens";
import { ErrorBoundary } from "../common/ErrorBoundary";
import { ConversationScreen } from "../thread/ConversationScreen";
import s from "./focus.module.css";

/** Longest the entrance waits for a thread that isn't cached yet. */
const MAX_DATA_WAIT_MS = 240;

/** The opened row's middle, as a transform origin inside the reader, so the
 *  email grows out of the row that was clicked. */
function rowOrigin(threadId: number, host: HTMLElement): string {
  const row = document.querySelector<HTMLElement>(`[data-fx-row="${threadId}"]`);
  const h = host.getBoundingClientRect();
  if (!row || h.height === 0) return "50% 0px";
  const r = row.getBoundingClientRect();
  const y = Math.min(Math.max(r.top + r.height / 2 - h.top, 0), h.height);
  return `50% ${Math.round(y)}px`;
}

/**
 * The open conversation. The email grows out of its row with a short fade,
 * after (1) its data is in, so it never swaps "Loading…" for the email
 * mid-animation, and (2) its first frame has painted, so the heavy first
 * layout doesn't eat the animation's opening frames. Only transform and
 * opacity animate, on the compositor. Esc closes with a quicker fade. J/K
 * between threads swap instantly. Duration and delay come from Settings.
 */
export function FocusReader({ threadId }: { threadId: number }) {
  const reduce = useReducedMotion();
  const [isPresent, safeToRemove] = usePresence();
  const contentRef = useRef<HTMLDivElement>(null);
  const { isLoading } = useThread(threadId);
  const { duration, delay } = useFocusOpenMotion();
  // Fixed at mount: changing the setting mid-open shouldn't restart anything.
  const [timing] = useState(() => ({ animated: !reduce && duration > 0, duration, delay }));
  const [waitedOut, setWaitedOut] = useState(false);
  const started = useRef(!timing.animated);
  const running = useRef<AnimationPlaybackControls[]>([]);
  const frame = useRef(0);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);

  // Hide before the first paint and aim the growth at the clicked row.
  useLayoutEffect(() => {
    const content = contentRef.current;
    if (!content || !timing.animated) return;
    content.style.opacity = "0";
    content.style.transformOrigin = rowOrigin(threadId, content);
    content.style.willChange = "transform, opacity";
    // Mount only: thread switches inside the reader are instant.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (started.current) return;
    const t = setTimeout(() => setWaitedOut(true), MAX_DATA_WAIT_MS);
    return () => clearTimeout(t);
  }, []);

  useEffect(() => {
    const content = contentRef.current;
    if (!content || started.current || !isPresent || (isLoading && !waitedOut)) return;
    // Two frames: the first lets React's commit paint (hidden), the second
    // starts the clock on a quiet main thread. Only count it as started once
    // it really starts: a cancelled frame (StrictMode's remount, a dep change)
    // must leave the next run free to try, or the email stays invisible.
    frame.current = requestAnimationFrame(() => {
      frame.current = requestAnimationFrame(() => {
        started.current = true;
        const d = timing.duration / 1000;
        const at = timing.delay / 1000;
        const ease = [...motionTokens.ease.enter] as [number, number, number, number];
        const fade = animate(content, { opacity: [0, 1] }, { duration: d * 0.6, delay: at, ease });
        const grow = animate(
          content,
          { transform: ["translate3d(0,6px,0) scale(0.975)", "translate3d(0,0,0) scale(1)"] },
          { duration: d, delay: at, ease },
        );
        running.current = [fade, grow];
        void Promise.all([fade, grow]).then(() => {
          // Leave no transform behind: it would make the reader a containing
          // block for fixed-position children and keep an extra layer alive.
          content.style.transform = "";
          content.style.opacity = "";
          content.style.willChange = "";
        });
      });
    });
    return () => cancelAnimationFrame(frame.current);
  }, [isLoading, waitedOut, isPresent, timing]);

  useEffect(() => {
    if (isPresent) return;
    const content = contentRef.current;
    cancelAnimationFrame(frame.current);
    running.current.forEach((a) => a.stop());
    if (!content || !timing.animated) {
      safeToRemove?.();
      return;
    }
    // Close is a short, clean fade (exits are quicker than entrances). No fold
    // back into the row: a shrinking panel left a ghost strip over the list.
    const done = animate(
      content,
      { opacity: 0, transform: "translate3d(0,6px,0)" },
      { duration: Math.min(timing.duration / 1000, 0.3) * 0.45, ease: [...motionTokens.ease.standard] },
    );
    void done.then(() => safeToRemove?.());
  }, [isPresent, timing, safeToRemove]);

  return (
    <div className={s.reader} data-closing={!isPresent || undefined}>
      <div ref={contentRef} className={s.readerContent}>
        <ErrorBoundary resetKey={threadId}>
          <ConversationScreen threadId={threadId} />
        </ErrorBoundary>
      </div>
    </div>
  );
}
