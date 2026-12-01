"use client";

import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, FocusEvent, KeyboardEvent, ReactNode } from "react";
import * as DropdownPrimitive from "@radix-ui/react-dropdown-menu";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { Check, ChevronDown } from "lucide-react";
import { motionTokens } from "../lib/motion-tokens";
import styles from "./dropdown-menu.module.css";

export interface DropdownItem { id?: string; label: string; detail?: string; current?: boolean; onSelect?: () => void; disabled?: boolean; icon?: ReactNode; destructive?: boolean; separatorBefore?: boolean; }
export interface DropdownMenuProps {
  label: string; items: DropdownItem[]; icon?: ReactNode; align?: "start" | "center" | "end";
  /** comail: controlled open state (e.g. opened by a keyboard shortcut). */
  open?: boolean; onOpenChange?: (open: boolean) => void;
  /** comail: shown after the label in the trigger, e.g. the shortcut keycap. */
  accessory?: ReactNode;
  /** Keep the menu open on selection and outside interaction, within this layer. */
  persistentContainer?: HTMLElement | null;
  /** Report the open persistent panel's width in layout pixels, or zero when hidden. */
  onPersistentWidthChange?: (width: number) => void;
  /** Keep the icon and accessible name, but hide the text and chevron. */
  iconOnly?: boolean;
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

export function DropdownMenu({
  label, items, icon, open, onOpenChange, accessory,
  persistentContainer, onPersistentWidthChange, iconOnly = false, align = "end",
}: DropdownMenuProps) {
  const persistent = persistentContainer != null;
  const reduced = useReducedMotion();
  const [highlight, setHighlight] = useState<Highlight | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const [menuNode, setMenuNode] = useState<HTMLDivElement | null>(null);
  const pointer = useRef(false);
  const clearTimer = useRef(0);
  useEffect(() => () => window.clearTimeout(clearTimer.current), []);
  useLayoutEffect(() => {
    if (!menuNode || !persistent || !onPersistentWidthChange) return;
    const measure = () => onPersistentWidthChange(menuNode.offsetWidth);
    const observer = new ResizeObserver(measure);
    observer.observe(menuNode, { box: "border-box" });
    measure();
    return () => {
      observer.disconnect();
      onPersistentWidthChange(0);
    };
  }, [menuNode, persistent, onPersistentWidthChange]);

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
  function onTriggerKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (!persistent || !open || event.altKey || event.ctrlKey || event.metaKey) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const enabled = menuNode?.querySelectorAll<HTMLElement>('[role="menuitem"]:not([aria-disabled="true"])');
    const item = enabled?.[event.key === "ArrowDown" ? 0 : enabled.length - 1];
    if (!item) return;
    event.preventDefault();
    event.stopPropagation();
    item.focus();
  }

  function onPersistentKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    // Radix reserves Tab inside menus. Return to the trigger so the next Tab
    // moves through the toolbar in its usual order while the panel stays open.
    if (event.key === "Tab") {
      event.preventDefault();
      triggerRef.current?.focus();
    }
    // Menu navigation and typeahead should never act on mail behind the panel.
    event.stopPropagation();
  }

  return (
    <DropdownPrimitive.Root
      modal={!persistent}
      open={open}
      onOpenChange={(next) => {
        if (next) {
          window.clearTimeout(clearTimer.current);
          setHighlight(null);
        }
        onOpenChange?.(next);
      }}
    >
      <DropdownPrimitive.Trigger
        ref={triggerRef}
        onKeyDown={onTriggerKeyDown}
        className={styles.trigger}
        type="button"
        data-icon-only={iconOnly || undefined}
        aria-label={iconOnly ? label : undefined}
        title={iconOnly ? label : undefined}
      >
        {icon && <span className={styles.triggerIcon} aria-hidden="true">{icon}</span>}
        {!iconOnly && (
          <>
            <TriggerLabel text={label} />
            {accessory}
            <ChevronDown className={styles.chevron} size={15} strokeWidth={1.8} aria-hidden="true" />
          </>
        )}
      </DropdownPrimitive.Trigger>
      <DropdownPrimitive.Portal container={persistentContainer}>
        <DropdownPrimitive.Content
          ref={setMenuNode}
          className={styles.menu}
          data-persistent={persistent || undefined}
          sideOffset={6}
          align={align}
          collisionPadding={12}
          loop
          onFocus={onMenuFocus}
          onPointerMoveCapture={() => { pointer.current = true; }}
          onKeyDownCapture={() => { pointer.current = false; }}
          onKeyDown={persistent ? onPersistentKeyDown : undefined}
          onInteractOutside={persistent ? (event) => {
            event.preventDefault();
            setHighlight(null);
          } : undefined}
          onCloseAutoFocus={persistent ? (event) => {
            if (document.activeElement !== document.body) event.preventDefault();
          } : undefined}
          onEscapeKeyDown={persistent ? (event) => {
            const target = event.target;
            if (target === triggerRef.current || (target instanceof Node && menuNode?.contains(target))) {
              event.stopPropagation();
            } else {
              // Escape outside the menu still belongs to the app's keyboard handler.
              event.preventDefault();
            }
          } : undefined}
        >
          {/* The highlight glides for the pointer and jumps for keyboard focus. */}
          <motion.span
            className={styles.highlight}
            data-tone={highlight?.danger ? "danger" : undefined}
            aria-hidden="true"
            initial={false}
            animate={highlight ? { y: highlight.top, height: highlight.height, opacity: 1 } : { opacity: 0 }}
            transition={{
              default: highlight?.glide && !reduced ? motionTokens.spring.morph : { duration: 0 },
              opacity: { duration: reduced ? 0 : motionTokens.duration.instant },
            }}
          />
          {items.map((item, index) => (
            <Fragment key={item.id ?? item.label}>
              {item.separatorBefore && <DropdownPrimitive.Separator className={styles.separator} />}
              <DropdownPrimitive.Item
                className={[styles.item, item.destructive ? styles.destructive : ""].filter(Boolean).join(" ")}
                data-tone={item.destructive ? "danger" : undefined}
                style={{ "--i": index } as CSSProperties}
                disabled={item.disabled}
                aria-current={item.current || undefined}
                textValue={item.label}
                onSelect={(event) => {
                  if (persistent) event.preventDefault();
                  item.onSelect?.();
                }}
              >
                {item.icon && <span className={styles.icon} aria-hidden="true">{item.icon}</span>}
                <span className={styles.itemText}>
                  <span className={styles.itemLabel}>{item.label}</span>
                  {item.detail && <span className={styles.itemDetail}>{item.detail}</span>}
                </span>
                {item.current && <Check className={styles.current} size={15} strokeWidth={1.8} aria-hidden="true" />}
              </DropdownPrimitive.Item>
            </Fragment>
          ))}
        </DropdownPrimitive.Content>
      </DropdownPrimitive.Portal>
    </DropdownPrimitive.Root>
  );
}

export default DropdownMenu;
