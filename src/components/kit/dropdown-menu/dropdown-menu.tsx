"use client";

import { Fragment, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, FocusEvent, ReactNode } from "react";
import * as DropdownPrimitive from "@radix-ui/react-dropdown-menu";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { Check, ChevronDown, ChevronRight, Search } from "lucide-react";
import { motionTokens } from "../lib/motion-tokens";
import styles from "./dropdown-menu.module.css";

export interface DropdownItem {
  id?: string; label: string; detail?: string; current?: boolean; onSelect?: (event: Event) => void; disabled?: boolean; icon?: ReactNode; destructive?: boolean; separatorBefore?: boolean;
  /** Tree rows: nesting level (0 = top), shown as indentation. */
  depth?: number;
  /** Tree rows with children: open or closed. Leave undefined for a leaf. */
  expanded?: boolean;
  /** Tree rows with children: flip `expanded`. The menu stays open. */
  onToggle?: () => void;
  /** A section heading (Mailboxes, Labels...): small, quiet, and opens or closes the rows under it via `expanded` / `onToggle`. */
  section?: boolean;
  /** Shown on a closed section heading, e.g. how many rows it holds. */
  count?: number;
  /** In a closed section or branch: kept in the menu (so it can animate and be found by the filter) but folded away. */
  hidden?: boolean;
  /** Full path, shown under the name while filtering (e.g. "Filter out/AIRBNB") and matched by the filter. */
  path?: string;
}
export interface DropdownMenuProps {
  label: string; description?: string; items: DropdownItem[]; icon?: ReactNode; align?: "start" | "center" | "end";
  /** comail: controlled open state (e.g. opened by a keyboard shortcut). */
  open?: boolean; onOpenChange?: (open: boolean) => void;
  /** comail: shown after the label in the trigger, e.g. the shortcut keycap. */
  accessory?: ReactNode;
  /** Keep the icon and accessible name, but hide the text and chevron. */
  iconOnly?: boolean;
  /** Long menus: a filter field on top. Typing anywhere in the menu filters it; Enter picks the first match. */
  filter?: { placeholder: string; empty: string };
  /** Shorter rows, for long menus. */
  dense?: boolean;
}

type Highlight = { top: number; height: number; danger: boolean; glide: boolean };

/** A new trigger label rises in while the old one leaves, and the trigger width springs to the measured text instead of snapping. */
function TriggerLabel({ text }: { text: string }) {
  const reduced = useReducedMotion();
  const measure = useRef<HTMLSpanElement>(null);
  const measured = useRef<string | null>(null);
  const [size, setSize] = useState<{ width: number | "auto"; animate: boolean }>({ width: "auto", animate: false });
  useLayoutEffect(() => {
    const node = measure.current;
    if (!node) return;
    const observer = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const current = node.textContent;
      // Only a text change morphs; the first measure and font swaps settle instantly.
      const animate = measured.current !== null && measured.current !== current;
      measured.current = current;
      setSize({ width: Math.ceil(entry.borderBoxSize?.[0]?.inlineSize ?? node.offsetWidth), animate });
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  return <motion.span className={styles.label} initial={false} animate={{ width: size.width }} transition={size.animate && !reduced ? motionTokens.spring.morph : { duration: 0 }}>
    <span ref={measure} className={styles.labelMeasure} aria-hidden="true">{text}</span>
    <AnimatePresence mode="popLayout" initial={false}>
      <motion.span key={text} className={styles.labelText} initial={reduced ? false : { opacity: 0, y: "0.3em", filter: `blur(${motionTokens.blur.soft}px)` }} animate={{ opacity: 1, y: 0, filter: "blur(0px)" }} exit={reduced ? { opacity: 0, transition: { duration: 0 } } : { opacity: 0, y: "-0.3em", filter: `blur(${motionTokens.blur.subtle}px)`, transition: { duration: motionTokens.duration.fast, ease: [...motionTokens.ease.standard] } }} transition={{ duration: motionTokens.duration.standard, ease: [...motionTokens.ease.enter] }}>{text}</motion.span>
    </AnimatePresence>
  </motion.span>;
}

const matches = (item: DropdownItem, q: string) => !item.section && (item.label.toLowerCase().includes(q) || !!item.path?.toLowerCase().includes(q));

export function DropdownMenu({ label, description, items, icon, open, onOpenChange, accessory, iconOnly = false, align = "end", filter, dense = false }: DropdownMenuProps) {
  const descriptionId = useId();
  const reduced = useReducedMotion();
  const [query, setQuery] = useState("");
  const q = query.trim().toLowerCase();
  const inputRef = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const firstMatch = () => contentRef.current?.querySelector<HTMLElement>('[role="menuitem"]:not([data-hidden]):not([data-disabled])');
  // Which rows show: while filtering, every match (folded or not); otherwise all but folded ones.
  const shown = (item: DropdownItem) => (q ? matches(item, q) : !item.hidden);
  const anyMatch = !q || items.some(item => matches(item, q));
  // Rows opened by a heading or branch cascade in one after another, counted from that heading.
  const revealOrder: number[] = [];
  let sinceToggle = -1;
  for (const item of items) {
    if (item.onToggle) { sinceToggle = 0; revealOrder.push(0); continue; }
    revealOrder.push(sinceToggle < 0 ? -1 : ++sinceToggle);
  }
  const [highlight, setHighlight] = useState<Highlight | null>(null);
  const pointer = useRef(false);
  const clearTimer = useRef(0);
  useEffect(() => () => window.clearTimeout(clearTimer.current), []);
  // Radix focuses the highlighted item (pointer or keyboard) and the content when the pointer leaves an item.
  function onMenuFocus(event: FocusEvent<HTMLDivElement>) {
    const item = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>('[role="menuitem"]') : null;
    window.clearTimeout(clearTimer.current);
    if (!item) {
      // A short grace period keeps the highlight gliding across separators and item gaps.
      clearTimer.current = window.setTimeout(() => setHighlight(null), pointer.current ? 70 : 0);
      return;
    }
    const next = { top: item.offsetTop, height: item.offsetHeight, danger: item.dataset.tone === "danger" };
    const glide = pointer.current;
    setHighlight(current => ({ ...next, glide: glide && current !== null }));
  }
  // comail: closing hands the keyboard back to the mail list, not the trigger, where ↓ and Enter would reopen the menu.
  return <DropdownPrimitive.Root open={open} onOpenChange={next => { if (next) { window.clearTimeout(clearTimer.current); setHighlight(null); setQuery(""); } onOpenChange?.(next); }}>
    {description && <span id={descriptionId} className="sr-only">{description}</span>}
    <DropdownPrimitive.Trigger className={styles.trigger} type="button" data-icon-only={iconOnly || undefined} aria-label={iconOnly ? label : undefined} aria-describedby={description ? descriptionId : undefined} title={iconOnly ? label : undefined}>{icon && <span className={styles.triggerIcon} aria-hidden="true">{icon}</span>}{!iconOnly && <><TriggerLabel text={label}/>{accessory}<ChevronDown className={styles.chevron} size={15} strokeWidth={1.8} aria-hidden="true"/></>}</DropdownPrimitive.Trigger>
    <DropdownPrimitive.Portal><DropdownPrimitive.Content ref={contentRef} className={styles.menu} data-dense={dense || undefined} sideOffset={6} align={align} collisionPadding={12} loop onCloseAutoFocus={event => event.preventDefault()} onFocus={onMenuFocus} onPointerMoveCapture={() => { pointer.current = true; }}
      onKeyDownCapture={event => {
        pointer.current = false;
        // Typing on a row goes to the filter instead of jumping by first letter.
        if (!filter || event.target === inputRef.current || event.metaKey || event.ctrlKey || event.altKey) return;
        if (event.key.length === 1 && event.key !== " ") { event.preventDefault(); event.stopPropagation(); setQuery(current => current + event.key); inputRef.current?.focus(); }
      }}
      onEscapeKeyDown={event => { if (q) { event.preventDefault(); setQuery(""); inputRef.current?.focus(); } }}>
      {filter && <div className={styles.filter}>
        <Search size={14} strokeWidth={1.8} aria-hidden="true"/>
        <input ref={inputRef} className={styles.filterInput} value={query} placeholder={filter.placeholder} aria-label={filter.placeholder} spellCheck={false} autoComplete="off"
          onChange={event => setQuery(event.target.value)}
          onKeyDown={event => {
            if (event.key === "ArrowDown") { event.preventDefault(); firstMatch()?.focus(); return; }
            if (event.key === "Enter") { event.preventDefault(); if (q) firstMatch()?.click(); return; }
            // Everything else is typing: keep it from the menu's own key handling.
            if (event.key !== "Escape" && event.key !== "Tab") event.stopPropagation();
          }}/>
      </div>}
      {/* One highlight glides between items for the pointer and jumps instantly for the keyboard. */}
      <motion.span className={styles.highlight} data-tone={highlight?.danger ? "danger" : undefined} aria-hidden="true" initial={false} animate={highlight ? { y: highlight.top, height: highlight.height, opacity: 1 } : { opacity: 0 }} transition={{ default: highlight?.glide && !reduced ? motionTokens.spring.morph : { duration: 0 }, opacity: { duration: reduced ? 0 : motionTokens.duration.instant } }}/>
      {items.map((item, index) => {
        const visible = shown(item);
        // While filtering the tree flattens: every match at the top level, with its path under it.
        const depth = q ? undefined : item.depth;
        const detail = q && item.path && item.path !== item.label ? item.path : item.detail;
        return <Fragment key={item.id ?? item.label}>{item.separatorBefore && !q && <DropdownPrimitive.Separator className={styles.separator}/>}<DropdownPrimitive.Item className={[styles.item, item.section ? styles.section : "", item.destructive ? styles.destructive : ""].filter(Boolean).join(" ")} data-tone={item.destructive ? "danger" : undefined} data-tree={depth !== undefined || undefined} data-detail={detail ? true : undefined} data-hidden={visible ? undefined : true} aria-hidden={visible ? undefined : true}
        style={{ "--i": index, ...(revealOrder[index] >= 0 ? { "--r": revealOrder[index] } : {}), ...(depth !== undefined ? { "--depth": depth } : {}) } as CSSProperties}
        disabled={item.disabled || !visible} aria-current={item.current || undefined} aria-expanded={item.expanded} textValue={item.label}
        onSelect={item.section ? event => { event.preventDefault(); item.onToggle?.(); } : item.onSelect}
        onKeyDown={item.onToggle ? event => {
          // Right opens a closed branch, Left closes an open one, as in any tree.
          if ((event.key === "ArrowRight" && !item.expanded) || (event.key === "ArrowLeft" && item.expanded)) { event.preventDefault(); event.stopPropagation(); item.onToggle?.(); }
        } : undefined}>
        {item.icon && <span className={styles.icon} aria-hidden="true">{item.icon}</span>}
        <span className={styles.itemText}>
          <span className={styles.itemLabel}>{item.label}</span>
          {detail && <span className={styles.itemDetail}>{detail}</span>}
        </span>
        {depth !== undefined && !item.section && (item.onToggle
          ? <span className={styles.disclosure} role="button" aria-hidden="true" data-open={item.expanded || undefined}
              // The chevron opens and closes the branch without picking the row.
              onPointerDown={event => { event.stopPropagation(); event.preventDefault(); }}
              onPointerUp={event => { event.stopPropagation(); event.preventDefault(); }}
              onClick={event => { event.stopPropagation(); event.preventDefault(); item.onToggle?.(); }}>
              <ChevronRight size={14} strokeWidth={1.8}/>
            </span>
          : null)}
        {item.section && !item.expanded && item.count ? <span className={styles.count}>{item.count}</span> : null}
        {item.section && <ChevronRight className={styles.sectionChevron} data-open={item.expanded || undefined} size={14} strokeWidth={1.8} aria-hidden="true"/>}
        {item.current && <Check className={styles.current} size={15} strokeWidth={1.8} aria-hidden="true"/>}
      </DropdownPrimitive.Item></Fragment>;
      })}
      {!anyMatch && filter && <div className={styles.empty}>{filter.empty}</div>}
    </DropdownPrimitive.Content></DropdownPrimitive.Portal>
  </DropdownPrimitive.Root>;
}

export default DropdownMenu;
