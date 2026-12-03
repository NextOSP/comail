"use client";

import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode, type WheelEvent } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { LayoutGroup, motion, useReducedMotion } from "motion/react";
import { motionTokens } from "../lib/motion-tokens";
import styles from "./segmented-control.module.css";

export interface Segment { value: string; label: string; /** Optional content after the label, such as a badge. */ accessory?: ReactNode; /** Optional icon before the label. */ icon?: ReactNode; }
export interface SegmentedControlProps {
  options: Segment[];
  value: string;
  onValueChange: (value: string) => void;
  label?: string;
  /** Called when the pointer or focus reaches an option, before it is chosen. Use it to start loading what that option shows. */
  onOptionIntent?: (value: string) => void;
  /** Stretch to the container's width and share it equally between the segments, like an iOS segmented control on a phone. */
  fullWidth?: boolean;
  /** Accessible labels for the optional horizontal scroll buttons. */
  scrollLabels?: { left: string; right: string };
  /** Which arrow keys move the selection. "horizontal" leaves Up and Down
   *  alone, for a tab bar above a list those keys navigate. Default: both. */
  arrowKeys?: "both" | "horizontal";
  className?: string;
}

function scrollEdges(node: HTMLElement) {
  const max = Math.max(0, node.scrollWidth - node.clientWidth);
  const offset = getComputedStyle(node).direction === "rtl" ? max + node.scrollLeft : node.scrollLeft;
  const left = Math.min(max, Math.max(0, offset));
  return { left: left > 1, right: max - left > 1 };
}

export default function SegmentedControl({
  options, value, onValueChange, label, onOptionIntent, fullWidth, scrollLabels, arrowKeys = "both", className,
}: SegmentedControlProps) {
  const id = useId();
  const reduced = useReducedMotion();
  const track = useRef<HTMLDivElement>(null);

  const leftButton = useRef<HTMLButtonElement>(null);
  const rightButton = useRef<HTMLButtonElement>(null);
  const lostFocus = useRef<HTMLButtonElement | null>(null);
  const [edges, setEdges] = useState({ left: false, right: false });
  const scrollOptions = scrollLabels ? options : null;

  useLayoutEffect(() => {
    const node = track.current;
    if (!node) return;
    const update = () => {
      const next = scrollEdges(node);
      node.toggleAttribute("data-fade-start", next.left);
      node.toggleAttribute("data-fade-end", next.right);
      if (!scrollOptions) return;

      const focused = node.ownerDocument.activeElement;
      if (!next.left && leftButton.current === focused) lostFocus.current = leftButton.current;
      if (!next.right && rightButton.current === focused) lostFocus.current = rightButton.current;
      setEdges((old) => old.left === next.left && old.right === next.right ? old : next);
    };
    node.addEventListener("scroll", update, { passive: true });
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    observer?.observe(node);
    if (scrollOptions) {
      // The viewport can keep the same width while tab names or badges resize.
      for (const child of node.children) observer?.observe(child);
    }
    update();
    return () => {
      node.removeEventListener("scroll", update);
      observer?.disconnect();
    };
  }, [options.length, scrollOptions]);

  useLayoutEffect(() => {
    if (!lostFocus.current) return;
    const doc = lostFocus.current.ownerDocument;
    if (doc.activeElement === doc.body || doc.activeElement === lostFocus.current) {
      const next = leftButton.current ?? rightButton.current ?? track.current?.querySelector<HTMLElement>('[data-value][tabindex="0"]');
      next?.focus({ preventScroll: true });
    }
    lostFocus.current = null;
  }, [edges]);

  // Reveal the selected tab after a selection change. Manual scrolling is
  // independent so users can inspect other tabs without moving the selection.
  const first = useRef(true);
  const hasArrows = scrollLabels != null;
  useEffect(() => {
    const node = track.current;
    const button = node?.querySelector<HTMLElement>('[aria-pressed="true"]');
    if (node && button && node.scrollWidth > node.clientWidth) {
      const room = hasArrows ? 32 : 20;
      const start = button.offsetLeft - room;
      const end = button.offsetLeft + button.offsetWidth + room - node.clientWidth;
      const left = node.scrollLeft > start ? start : Math.max(node.scrollLeft, end);
      if (left !== node.scrollLeft) node.scrollTo({ left, behavior: first.current || reduced ? "instant" : "smooth" });
    }
    first.current = false;
  }, [value, reduced, hasArrows]);

  const scrollTabs = (direction: number) => {
    const node = track.current;
    if (node) node.scrollBy({ left: direction * node.clientWidth * .75, behavior: reduced ? "instant" : "smooth" });
  };

  function onArrowWheel(event: WheelEvent<HTMLButtonElement>) {
    const node = track.current;
    const delta = event.deltaX || (event.shiftKey ? event.deltaY : 0);
    if (!node || !delta) return;
    // The arrows sit over the scrollport. Keep horizontal gestures working
    // when the pointer is on one of them as well.
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? node.clientWidth : 1;
    node.scrollBy({ left: delta * unit, behavior: "instant" });
  }

  // Arrow keys, Home and End move the selection like a tab list; only the selected option is a tab stop.
  const selectedIndex = Math.max(0, options.findIndex(option => option.value === value));
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const last = options.length - 1;
    const vertical = arrowKeys === "both";
    const target = event.key === "ArrowRight" || (vertical && event.key === "ArrowDown") ? (selectedIndex === last ? 0 : selectedIndex + 1)
      : event.key === "ArrowLeft" || (vertical && event.key === "ArrowUp") ? (selectedIndex === 0 ? last : selectedIndex - 1)
        : event.key === "Home" ? 0 : event.key === "End" ? last : -1;
    if (target < 0 || !options[target]) return;
    event.preventDefault();
    if (hasArrows) event.stopPropagation();
    onValueChange(options[target].value);
    track.current?.querySelector<HTMLElement>(`[data-value="${CSS.escape(options[target].value)}"]`)?.focus({ preventScroll: true });
  };

  const trackId = `${id}-track`;
  function scrollArrow(side: "left" | "right") {
    if (!scrollLabels || !edges[side]) return null;
    const left = side === "left";
    const Chevron = left ? ChevronLeft : ChevronRight;
    return (
      <button
        ref={left ? leftButton : rightButton}
        type="button"
        className={`${styles.scrollButton} ${left ? styles.scrollLeft : styles.scrollRight}`}
        aria-label={scrollLabels[side]}
        aria-controls={trackId}
        title={scrollLabels[side]}
        onClick={() => scrollTabs(left ? -1 : 1)}
        onWheel={onArrowWheel}
      >
        <Chevron size={17} strokeWidth={1.75} aria-hidden="true" />
      </button>
    );
  }

  return <div className={`${styles.root} ${className ?? ""}`} role="group" aria-label={label} data-full-width={fullWidth || undefined} data-scroll-arrows={hasArrows || undefined}>
    {scrollArrow("left")}
    <LayoutGroup id={id}><motion.div id={trackId} ref={track} layoutScroll className={styles.track}>
      {options.map((option, index) => <button key={option.value} id={`${id}-${option.value}`} className={styles.button} type="button" data-value={option.value} aria-pressed={value === option.value} tabIndex={index === selectedIndex ? 0 : -1} onClick={() => onValueChange(option.value)} onKeyDown={onKeyDown} onPointerEnter={onOptionIntent ? () => onOptionIntent(option.value) : undefined} onFocus={onOptionIntent ? () => onOptionIntent(option.value) : undefined}>
        {value === option.value && <motion.span className={styles.selection} layoutId="selection" layoutDependency={value} transition={reduced ? { duration: 0 } : motionTokens.spring.morph} aria-hidden="true" />}
        <span className={styles.label}>{option.icon}{option.label}{option.accessory}</span>
      </button>)}
    </motion.div></LayoutGroup>
    {scrollArrow("right")}
  </div>;
}
