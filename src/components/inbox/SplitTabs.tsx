import { useEffect, useMemo, useRef, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { displayShortcut, useShortcutHint } from "../../keyboard/registry";
import { activeInboxTabKey, inboxNavTab, inboxTabOrder } from "../../lib/splitOrder";
import { useModHeld } from "../../lib/useModHeld";
import { useVisibleInboxTabs } from "../../lib/hideEmptyTabs";
import { useTabNewMail } from "../../lib/useTabNewMail";
import {
  formatTabCount,
  tabCount,
  useGmailLabelFolders,
  useLabels,
  useSettings,
  useSplits,
  useTabTotals,
  useUnreadCounts,
} from "../../queries/hooks";
import { useUi } from "../../stores/ui";

/** `inline`: drawn inside the classic top bar - bold active name, no underline,
 *  no "Tab to switch" hint - instead of as its own row under it. */
export function SplitTabs({ inline = false }: { inline?: boolean } = {}) {
  const { t } = useTranslation();
  const splitId = useUi((s) => s.splitId);
  const labelFilter = useUi((s) => s.labelFilter);
  const folderFilter = useUi((s) => s.folderFilter);
  const accountFilter = useUi((s) => s.accountFilter);
  const selectInboxTab = useUi((s) => s.selectInboxTab);
  const { data: splits } = useSplits();
  const { data: labels } = useLabels();
  const { data: settings } = useSettings();
  const { data: counts } = useUnreadCounts(accountFilter);
  const countMode = settings?.tabCounts ?? "unread";
  const { data: totals } = useTabTotals(accountFilter, countMode === "all");
  // While ⌘/Ctrl is held, reveal each tab's jump-to number (Cmd+1..9), unless
  // the user moved that tab's shortcut off ⌘/Ctrl+N.
  const modHeld = useModHeld();
  const hint = useShortcutHint();
  const jumpsByNumber = (n: number) => hint(`split-tab-${n}`, `mod+${n}`) === displayShortcut(`mod+${n}`);
  const tabRefs = useRef(new Map<string, HTMLButtonElement>());

  const autoLabels = settings?.autoLabelsEnabled !== false;
  const gmailFolders = useGmailLabelFolders(accountFilter);
  const allTabs = useMemo(
    () => inboxTabOrder(splits, labels, autoLabels, gmailFolders).map((item) => inboxNavTab(item, {
      important: t("inbox:split.important"),
      other: t("inbox:split.other"),
    })),
    [splits, labels, autoLabels, gmailFolders, t],
  );
  // null = the sidebar's unsplit "Inbox": no tab is highlighted (see activeInboxTabKey).
  const activeKey = activeInboxTabKey(splitId, labelFilter, folderFilter);
  const tabs = useVisibleInboxTabs(allTabs, accountFilter, activeKey);
  // Roving tabindex: the active tab, or the first one while none is active.
  const focusKey = activeKey != null && tabs.some((tab) => tab.key === activeKey) ? activeKey : tabs[0]?.key;

  // Mail that landed in a background tab since it was last viewed.
  const isNew = useTabNewMail(tabs, counts, accountFilter, activeKey);

  // Keep the active tab visible when switching by keyboard with many tabs.
  useEffect(() => {
    if (activeKey == null) return;
    tabRefs.current.get(activeKey)?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [activeKey]);

  // WAI-ARIA tabs: arrows / Home / End move between tabs (and select them).
  // Handled here, with propagation stopped, so the global arrow-key thread
  // navigation doesn't also fire while a tab has focus.
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const cur = tabs.findIndex((tab) => tab.key === focusKey);
    const rtl = getComputedStyle(e.currentTarget).direction === "rtl";
    let next: number;
    if (e.key === "ArrowRight") next = cur + (rtl ? -1 : 1);
    else if (e.key === "ArrowLeft") next = cur + (rtl ? 1 : -1);
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    else return;
    e.preventDefault();
    e.stopPropagation();
    const tab = tabs[(next + tabs.length) % tabs.length];
    if (!tab) return;
    selectInboxTab(tab);
    tabRefs.current.get(tab.key)?.focus();
  };

  return (
    <div
      className={
        inline
          ? "flex min-w-0 shrink items-center overflow-x-auto overflow-y-hidden [scrollbar-width:none]"
          : "relative z-10 flex shrink-0 items-center gap-1 overflow-x-auto overflow-y-hidden bg-bg1 px-5"
      }
    >
      <div
        role="tablist"
        aria-label={t("common:splitTabs.label")}
        className={`flex items-center ${inline ? "gap-0.5" : "gap-1"}`}
        onKeyDown={onKeyDown}
      >
        {tabs.map((tab, index) => (
          <SplitTab
            key={tab.key}
            ref={(el) => {
              if (el) tabRefs.current.set(tab.key, el);
              else tabRefs.current.delete(tab.key);
            }}
            name={tab.name}
            color={tab.color}
            count={tabCount(countMode, tab, counts, totals)}
            countLabel={countMode === "all" ? "total" : "unread"}
            // The open tab's pile is in view, so "all" hides its number; the
            // slot keeps its width so switching tabs doesn't shift the bar.
            hideCount={countMode === "all" && activeKey === tab.key}
            hasNew={isNew(tab.key)}
            keyHint={index < 9 && jumpsByNumber(index + 1) ? String(index + 1) : undefined}
            showKeyHint={modHeld}
            active={activeKey === tab.key}
            inline={inline}
            focusable={focusKey === tab.key}
            onClick={() => selectInboxTab(tab)}
          />
        ))}
      </div>
      {/* Hidden on narrow windows, where the tabs need the room. */}
      {!inline && (
        <span className="ms-auto hidden pb-1 text-xs whitespace-nowrap text-ink-faint min-[900px]:inline">
          {t("common:splitTabs.tabToSwitch")}
        </span>
      )}
    </div>
  );
}

function SplitTab({
  ref,
  name,
  color,
  count: rawCount,
  countLabel,
  hideCount,
  hasNew,
  keyHint,
  showKeyHint,
  active,
  inline,
  focusable,
  onClick,
}: {
  ref: (el: HTMLButtonElement | null) => void;
  name: string;
  color?: string | null;
  /** the number beside the name (unread or total, per the tab-count setting) */
  count: number | undefined;
  /** what the number counts, for screen readers */
  countLabel: "unread" | "total";
  /** keep the number's room but don't show it (the open tab under "all") */
  hideCount: boolean;
  /** mail arrived since the user last viewed this tab */
  hasNew: boolean;
  /** jump-to number (Cmd+1..9) */
  keyHint?: string;
  /** show the jump-to number in place of the unread count (⌘/Ctrl held) */
  showKeyHint: boolean;
  active: boolean;
  /** top-bar style: weight, not an underline, marks the open tab */
  inline: boolean;
  /** the roving-tabindex stop of the tablist */
  focusable: boolean;
  onClick: () => void;
}) {
  const { t } = useTranslation();
  const count = rawCount ?? 0;
  const hint = showKeyHint && keyHint;
  const countCell = (
    <span className="grid shrink-0 items-center justify-items-end" aria-hidden>
      <span
        className={`text-sm font-normal text-ink-faint tabular-nums [grid-area:1/1] ${hint || hideCount ? "invisible" : ""}`}
      >
        {formatTabCount(count)}
      </span>
      {keyHint && <span className={`co-kbd [grid-area:1/1] ${hint ? "" : "invisible"}`}>{keyHint}</span>}
    </span>
  );
  return (
    <button
      ref={ref}
      role="tab"
      aria-selected={active}
      tabIndex={focusable ? 0 : -1}
      title={name}
      // A click selects without moving focus, so Tab keeps cycling splits.
      onMouseDown={(e) => e.preventDefault()}
      onClick={onClick}
      className={
        inline
          ? `relative flex h-8 shrink-0 items-center gap-1.5 rounded-control px-2.5 text-md whitespace-nowrap transition-colors ${
              active
                ? "font-medium text-ink"
                : hasNew
                  ? "text-ink-muted hover:text-ink"
                  : "text-ink-faint hover:text-ink-muted"
            }`
          : `relative flex shrink-0 items-center gap-1.5 px-3 pt-3 pb-2.5 text-md whitespace-nowrap transition-colors ${
              active
                ? "text-ink after:absolute after:inset-x-3 after:bottom-0 after:h-0.5 after:rounded-full after:bg-accent"
                : hasNew
                  ? "text-ink-muted"
                  : "text-ink-faint hover:text-ink-muted"
            }`
      }
    >
      {color && <span className="size-2 shrink-0 rounded-full" style={{ backgroundColor: color }} aria-hidden />}
      {hasNew && (
        <>
          <span className="size-1.5 shrink-0 rounded-full bg-accent" aria-hidden />
          <span className="sr-only">{t("common:splitTabs.newMail")}</span>
        </>
      )}
      {count > 0 && hideCount && !hint ? (
        // The open tab under "all" counts: an invisible copy of name + number
        // holds the tab at its usual width, and the name sits centered over
        // it, so the spare room reads as padding rather than a missing number.
        <span className="grid items-center">
          <span className="invisible flex items-center gap-1.5 [grid-area:1/1]" aria-hidden>
            <span className="max-w-[16ch] truncate">{name}</span>
            {countCell}
          </span>
          <span className="max-w-[16ch] truncate justify-self-center [grid-area:1/1]">{name}</span>
        </span>
      ) : (
        <>
          <span className="max-w-[16ch] truncate">{name}</span>
          {/* At rest a tab is just name + count. With a count, the jump-to
              number overlays it in one grid cell so holding ⌘/Ctrl doesn't
              shift tabs; a count-less tab shows the number only while held,
              so it never carries a blank placeholder. */}
          {count > 0
            ? countCell
            : hint && (
                <span className="co-kbd shrink-0" aria-hidden>
                  {keyHint}
                </span>
              )}
        </>
      )}
      {count > 0 && !hideCount && (
        <span className="sr-only">
          {countLabel === "total"
            ? t("common:splitTabs.total", { count })
            : t("common:splitTabs.unread", { count })}
        </span>
      )}
    </button>
  );
}
