import { displaySubject } from "../../lib/subject";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Bell, Check, ChevronDown, ChevronRight, Clock, Newspaper, Paperclip, Star } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import type { AccountMarker, Address, Label, ThreadSummary } from "../../ipc/types";
import { buildCommandContext } from "../../keyboard/context";
import { folderLeafName } from "../../lib/folders";
import {
  accountColor,
  accountShortName,
  addressName,
  participantSummary,
  primaryCorrespondent,
  relativeTime,
} from "../../lib/format";
import { buildListItems, bundledThreadIds, inlineThreadOrder, type Bundle } from "../../lib/listItems";
import { useBundles, useLeaveEmptiedTab } from "../../lib/useBundles";
import { indexAtOffset, useRowSweep } from "../../lib/useRowSweep";
import {
  flattenThreads,
  prefetchThread,
  useAccounts,
  useFolders,
  useLabels,
  useSenderAvatar,
  formatTabCount,
  useSettings,
  useSplits,
  useThreads,
} from "../../queries/hooks";
import { SPLIT_IMPORTANT, SPLIT_OTHER, useUi } from "../../stores/ui";
import { Avatar } from "../kit/avatar/avatar";
import { Skeleton } from "../kit/skeleton/skeleton";
import { bundleSenders } from "../inbox/BundleRow";
import { bundleRowTargets } from "../../keyboard/hoverTarget";
import { AsideTray } from "../common/AsideTray";
import { ReauthBanner } from "../common/ReauthBanner";
import { IconButton } from "../ui/Button";
import s from "./focus.module.css";

const ROW = 48;
/** Removal beats: the row slides out, then the gap closes (keep LEAVE_MS in
 *  step with the fx-row-out animation in focus.module.css). */
const LEAVE_MS = 140;
const CLOSE_MS = 200;
const NO_IDS: ReadonlySet<number> = new Set();
const reducedMotion = () =>
  typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Stable identity of a list item across rebuilds (matches the render keys). */
function itemKey(item: ReturnType<typeof buildListItems>[number]): string {
  switch (item.kind) {
    case "header":
      return `h-${item.key}`;
    case "bundle":
      return `b-${item.bundle.key}`;
    case "bundleMore":
      return `m-${item.bundle.key}`;
    default:
      return `t-${item.thread.id}`;
  }
}

/** Classic ("compact") inbox UI: one tight line per thread, no avatar. */
const ROW_COMPACT = 36;
/** Room under the last row: the bottom fade and the floating command bar. */
const LIST_BOTTOM = 96;
const GROUP = 36;

/**
 * Focus list: one calm column of one-line rows (kit inbox-triage rhythm:
 * 12px radius, 12px padding, weight and an accent time for unread). The
 * keyboard cursor and hover fill in place instantly; only removals animate.
 * Selection, cursor, and visible order live in the shared ui store, so every
 * existing shortcut (J/K, E, H, S, X, Shift+J…) works unchanged.
 */
export function FocusList({ hidden }: { hidden: boolean }) {
  const { t } = useTranslation();
  const view = useUi((st) => st.view);
  const splitId = useUi((st) => st.splitId);
  const { data: splits } = useSplits();
  const labelFilter = useUi((st) => st.labelFilter);
  const folderFilter = useUi((st) => st.folderFilter);
  const accountFilter = useUi((st) => st.accountFilter);
  const selectedThreadId = useUi((st) => st.selectedThreadId);
  const selectedIndex = useUi((st) => st.selectedIndex);
  const selection = useUi((st) => st.selection);
  const selectThread = useUi((st) => st.selectThread);

  const { data: accounts } = useAccounts();
  const { data: labels } = useLabels();
  const { data: settings } = useSettings();
  // Which account a row belongs to, as in the classic list (#166): a colour
  // tag on each row while all accounts are shown together.
  const accountMeta = useMemo(() => {
    if (accountFilter != null || (accounts ?? []).length < 2 || settings?.showAccountBadges === false) {
      return undefined;
    }
    return new Map(
      (accounts ?? []).map((a) => [
        a.id,
        {
          color: accountColor(a, settings?.accountColors),
          name: accountShortName(a, settings?.accountShortNames),
          email: a.email,
        },
      ]),
    );
  }, [accounts, accountFilter, settings?.accountColors, settings?.accountShortNames, settings?.showAccountBadges]);
  const { data: folders } = useFolders(accountFilter);
  const photos = settings?.showSenderPhotos ?? true;
  // Settings > Appearance > Inbox UI. Classic is the compact list without
  // avatars; Avatar keeps the taller rows with sender photos or initials.
  // (Thread style only changes the open conversation, never these rows.)
  const compact = settings?.inboxUi !== "avatar";
  const rowHeight = compact ? ROW_COMPACT : ROW;
  const selfEmails = useMemo(
    () => new Set((accounts ?? []).map((a) => a.email.toLowerCase())),
    [accounts],
  );
  const labelMap = useMemo(() => new Map((labels ?? []).map((l) => [l.id, l])), [labels]);

  const query = useThreads(view, view === "inbox" ? splitId : null, accountFilter, labelFilter, folderFilter);
  const loaded = useMemo(() => flattenThreads(query.data), [query.data]);

  // Settings > Show other tabs at the top (Avatar inbox UI): the other inbox
  // tabs collapse into bundle rows above Important, or sit among the threads
  // by their newest mail when "Mix bundles into the list" is on. Expanded
  // inline bundles add their threads in display order, like ThreadOrderSync.
  const { bundles, show: showBundles, inline, inBundle } = useBundles();
  const expandedBundles = useUi((st) => st.expandedBundles);
  const threads = useMemo(
    () => (inline ? inlineThreadOrder(loaded, bundles, expandedBundles) : loaded),
    [inline, loaded, bundles, expandedBundles],
  );
  const listBundles = showBundles ? bundles : NO_BUNDLES;
  // Rows that open and close with an inline bundle are not removals.
  const bundledRef = useRef<ReadonlySet<number>>(new Set());
  bundledRef.current = useMemo(
    () => (inline ? bundledThreadIds(bundles) : new Set<number>()),
    [inline, bundles],
  );

  // Title: the folder, label, or tab being looked at. Inbox tabs without a
  // label or folder (Other, custom splits) are named too (#190); the
  // Important tab is the inbox itself.
  const activeFolder = folders?.find((f) => f.id === folderFilter);
  const viewName = t(`common:view.${view}`);
  const title = activeFolder
    ? folderLeafName(activeFolder)
    : labelFilter != null
      ? (labels?.find((l) => l.id === labelFilter)?.name ?? viewName)
      : view === "inbox" && splitId === SPLIT_OTHER
        ? t("inbox:split.other")
        : view === "inbox" && splitId != null && splitId !== SPLIT_IMPORTANT
          ? (splits?.find((sp) => sp.id === splitId)?.name ?? viewName)
          : viewName;
  const unread = loaded.reduce((n, th) => n + (th.unreadCount > 0 ? 1 : 0), 0);

  // Removals (done, snooze, trash, delete) animate in two beats: the row
  // slides out, then the rows below glide up into its place. Anything else
  // (tab switch, refetch, new mail) swaps in place.
  const [rows, setRows] = useState(threads);
  const [leaving, setLeaving] = useState<ReadonlySet<number>>(NO_IDS);
  const [closing, setClosing] = useState(false);
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const latestRef = useRef(threads);
  latestRef.current = threads;
  const removal = useRef<{ timers: ReturnType<typeof setTimeout>[] } | null>(null);
  const commit = useCallback(() => {
    removal.current?.timers.forEach(clearTimeout);
    removal.current = null;
    setRows(latestRef.current);
    setLeaving(NO_IDS);
    setClosing(false);
  }, []);
  useEffect(() => () => removal.current?.timers.forEach(clearTimeout), []);
  useEffect(() => {
    const prev = rowsRef.current;
    const next = new Set(threads.map((th) => th.id));
    const prevIds = new Set(prev.map((th) => th.id));
    const bundled = bundledRef.current;
    const removed = prev.filter((th) => !next.has(th.id) && !bundled.has(th.id)).map((th) => th.id);
    const kept = prev.length - removed.length;
    const gained = threads.filter((th) => !prevIds.has(th.id) && !bundled.has(th.id)).length;
    // A removal keeps most rows and adds at most a backfill from the next
    // page; a tab switch or reload replaces the list.
    const isRemoval = removed.length > 0 && removed.length <= 25 && kept > 0 && gained <= removed.length;
    if (removal.current) {
      // Already animating: a refetch or a second action lands mid-way. Fold
      // new removals into the fade and let the running animation commit the
      // latest list, instead of cutting it off.
      if (!isRemoval && removed.length > 0 && kept === 0) commit();
      else if (removed.length > 0) setLeaving((cur) => new Set([...cur, ...removed]));
      return;
    }
    if (!isRemoval || reducedMotion()) {
      commit();
      return;
    }
    setLeaving(new Set(removed));
    const timers: ReturnType<typeof setTimeout>[] = [];
    removal.current = { timers };
    timers.push(
      setTimeout(() => {
        setClosing(true);
        timers.push(setTimeout(commit, CLOSE_MS));
      }, LEAVE_MS),
    );
  }, [threads, commit]);

  const items = useMemo(
    () => buildListItems(rows, true, listBundles, Date.now(), undefined, inline ? { expanded: expandedBundles } : undefined),
    [rows, listBundles, inline, expandedBundles],
  );
  const itemsRef = useRef(items);
  itemsRef.current = items;
  // While closing the gap, each surviving item slides from where it is to
  // where it will be after the commit, so the commit itself moves nothing.
  const targetTops = useMemo(() => {
    if (!closing) return null;
    const after = buildListItems(
      rows.filter((th) => !leaving.has(th.id)),
      true,
      listBundles,
      Date.now(),
      undefined,
      inline ? { expanded: expandedBundles } : undefined,
    );
    const tops = new Map<string, number>();
    let y = 0;
    for (const it of after) {
      tops.set(itemKey(it), y);
      y += it.kind === "header" ? GROUP : rowHeight;
    }
    return tops;
  }, [closing, rows, leaving, listBundles, inline, expandedBundles, rowHeight]);

  // Keep a valid cursor as the list changes.
  useEffect(() => {
    if (threads.length === 0) {
      if (!hidden && !query.isLoading && selectedThreadId != null) selectThread(0, null);
      return;
    }
    if (selectedThreadId == null || !threads.some((th) => th.id === selectedThreadId)) {
      const idx = Math.min(selectedIndex, threads.length - 1);
      selectThread(idx, threads[idx]?.id ?? null);
    } else {
      const idx = threads.findIndex((th) => th.id === selectedThreadId);
      if (idx >= 0 && idx !== selectedIndex) selectThread(idx, selectedThreadId);
    }
  }, [threads, selectedThreadId, selectedIndex, selectThread, hidden, query.isLoading]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => (itemsRef.current[i]?.kind === "header" ? GROUP : rowHeight),
    overscan: 12,
    // The bottom of the list sits under the fade and the floating command
    // bar: room to scroll the last rows above them, and the keyboard cursor
    // kept clear of them (and of the top edge).
    paddingEnd: LIST_BOTTOM,
    scrollPaddingEnd: LIST_BOTTOM,
    scrollPaddingStart: 8,
    // Don't force a synchronous React render on every scroll event; let
    // React batch it into the next frame. Keeps scrolling at 120Hz.
    useFlushSync: false,
  });
  // Press-and-drag over rows selects the range, like the classic list.
  // Headers are shorter than rows, so the row under the pointer is found by
  // walking the same sizes the virtualizer uses.
  const rowHeightRef = useRef(rowHeight);
  rowHeightRef.current = rowHeight;
  const { onGutterDown, onRowDown } = useRowSweep(
    scrollRef,
    itemsRef,
    useCallback(
      (y: number, list: typeof items) =>
        indexAtOffset(y, list, (it) => (it.kind === "header" ? GROUP : rowHeightRef.current)),
      [],
    ),
  );
  // Group headers are shorter than rows, so sizes are per index: re-measure
  // whenever the items move.
  useEffect(() => virtualizer.measure(), [items, virtualizer, rowHeight]);

  // Keep the keyboard cursor on screen (also when it moved while reading, so
  // closing the reader lands back on the right row).
  useEffect(() => {
    if (selectedThreadId == null) return;
    const list = itemsRef.current;
    const idx = list.findIndex((it) => it.kind === "thread" && it.thread.id === selectedThreadId);
    if (idx < 0) return;
    // The first email goes all the way up, so the group label and any other
    // tabs' rows above it (which the cursor skips) show too.
    if (!list.slice(0, idx).some((it) => it.kind === "thread")) virtualizer.scrollToOffset(0);
    else virtualizer.scrollToIndex(idx, { align: "auto" });
  }, [selectedThreadId, virtualizer]);

  const { hasNextPage, isFetchingNextPage, fetchNextPage } = query;
  const virtualItems = virtualizer.getVirtualItems();
  const lastIndex = virtualItems[virtualItems.length - 1]?.index ?? 0;
  useEffect(() => {
    if (hasNextPage && !isFetchingNextPage && lastIndex >= items.length - 12) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, fetchNextPage, lastIndex, items.length]);

  // Hover intent warms the thread cache so a click paints from cache.
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onHover = useCallback((id: number | null) => {
    if (hoverTimer.current) clearTimeout(hoverTimer.current);
    hoverTimer.current = id == null ? null : setTimeout(() => prefetchThread(id), 80);
  }, []);
  useEffect(() => {
    if (selectedThreadId != null) prefetchThread(selectedThreadId);
  }, [selectedThreadId]);

  const onRowClick = useCallback((id: number, e: MouseEvent) => {
    const st = useUi.getState();
    if (e.shiftKey) st.selectRange(id, true);
    else if (e.metaKey || e.ctrlKey) st.toggleSelect(id);
    else st.openThread(id);
  }, []);
  const onContextMenu = useCallback((id: number, e: MouseEvent) => {
    e.preventDefault();
    const st = useUi.getState();
    const th = rowsRef.current.find((r) => r.id === id);
    const inSelection = st.selection.length > 0 && st.selection.includes(id);
    if (!inSelection) {
      const idx = rowsRef.current.findIndex((r) => r.id === id);
      st.set({ selection: [], selectedThreadId: id, selectedIndex: idx < 0 ? 0 : idx });
    }
    st.set({
      contextMenu: {
        x: e.clientX,
        y: e.clientY,
        targets: inSelection ? st.selection : [id],
        unread: (th?.unreadCount ?? 0) > 0,
        starred: th?.isStarred ?? false,
      },
    });
  }, []);
  const onQuick = useCallback((id: number, action: "done" | "later" | "star") => {
    const st = useUi.getState();
    if (st.selectedThreadId !== id) {
      const idx = rowsRef.current.findIndex((r) => r.id === id);
      st.set({ selectedThreadId: id, selectedIndex: idx < 0 ? 0 : idx });
    }
    const ctx = buildCommandContext([id]);
    if (action === "done") ctx.act("archive");
    else if (action === "later") ctx.openSnooze();
    else ctx.toggleStar();
  }, []);

  const loading = query.isLoading;
  const empty = !loading && rows.length === 0 && listBundles.length === 0;
  const onOpenBundle = useCallback((b: Bundle) => {
    const st = useUi.getState();
    if (inline) st.toggleBundle(b.key);
    // One email in the bundle: open it, not a tab holding just it (#234).
    else if (b.threads.length === 1 && !b.hasMore) st.openThread(b.threads[0].id);
    else st.selectInboxTab(b);
  }, [inline]);
  const onShowAllBundle = useCallback((b: Bundle) => useUi.getState().selectInboxTab(b), []);
  useLeaveEmptiedTab(threads.length, query.isLoading);
  const selectionSet = useMemo(() => new Set(selection), [selection]);

  return (
    <div className={s.listLayer} data-hidden={hidden || undefined} aria-hidden={hidden || undefined}>
      <div className={s.listHead}>
        {inBundle && (
          // Tabs hidden behind bundles (#226): this tab stands alone, with
          // a way back. Esc goes back too.
          <IconButton
            icon="chevronLeft"
            label={t("common:focus.backToImportant")}
            title={`${t("common:focus.backToImportant")} (Esc)`}
            className="-ms-2 self-center"
            onClick={() => useUi.getState().selectInboxTab({ splitId: SPLIT_IMPORTANT })}
          />
        )}
        <h1 className={s.listTitle}>{title}</h1>
        {unread > 0 && <span className={s.listCount}>{t("common:focus.unread", { count: unread })}</span>}
        {/* Set aside (#225): in the header, where the floating command bar
            and the list's bottom fade can't cover it. */}
        <AsideTray className={s.asideTray} />
      </div>
      {/* An account that needs signing in again stops syncing: say so here,
          not only with the top bar's status icon. */}
      <ReauthBanner className="mx-3 mb-2 rounded-control border border-hairline" />
      {loading ? (
        <div className={s.skeletons}>
          {Array.from({ length: 8 }, (_, i) => (
            <Skeleton key={i} avatar lines={2} label={t("common:loading")} />
          ))}
        </div>
      ) : empty ? (
        <div className={s.empty}>
          <div className={s.emptyTitle}>{t("inbox:zero.allDone")}</div>
          <div className={s.emptyHint}>{t("common:focus.emptyHint")}</div>
        </div>
      ) : (
        <div ref={scrollRef} className={s.scroller} data-selecting={selection.length > 0 || undefined}>
          <div style={{ position: "relative", height: virtualizer.getTotalSize() }}>
            {virtualItems.map((vi) => {
              const item = items[vi.index];
              if (!item) return null;
              const target = targetTops?.get(itemKey(item));
              const shift = target == null ? 0 : target - vi.start;
              const style = {
                position: "absolute",
                top: vi.start,
                left: 0,
                right: 0,
                height: vi.size,
                ...(targetTops && {
                  transform: shift ? `translate3d(0, ${shift}px, 0)` : undefined,
                  transition: `transform ${CLOSE_MS}ms cubic-bezier(0.2, 0.8, 0.2, 1)`,
                }),
              } as const;
              if (item.kind === "header") {
                return (
                  <div key={`h-${item.key}`} style={style} className={s.group} data-compact={compact || undefined}>
                    {item.label}
                  </div>
                );
              }
              if (item.kind === "bundle") {
                return (
                  <div key={`b-${item.bundle.key}`} style={style}>
                    <FocusBundleRow
                      bundle={item.bundle}
                      expanded={inline ? (item.expanded ?? false) : undefined}
                      selfEmails={selfEmails}
                      photos={photos}
                      onOpen={onOpenBundle}
                    />
                  </div>
                );
              }
              if (item.kind === "bundleMore") {
                return (
                  <div key={`m-${item.bundle.key}`} style={style} className={s.nested}>
                    <button
                      type="button"
                      className={s.bundleMore}
                      onClick={() => onShowAllBundle(item.bundle)}
                    >
                      {t("inbox:bundle.showAll", { name: item.bundle.name })}
                    </button>
                  </div>
                );
              }
              const th = item.thread;
              return (
                <div key={th.id} style={style} className={item.nested ? s.nested : undefined}>
                  <FocusRow
                    thread={th}
                    active={th.id === selectedThreadId}
                    checked={selectionSet.has(th.id)}
                    leaving={leaving.has(th.id)}
                    selfEmails={selfEmails}
                    labelMap={labelMap}
                    account={accountMeta?.get(th.accountId)}
                    marker={settings?.accountMarker ?? "label"}
                    photos={photos}
                    showPreview={settings?.showMessagePreviews !== false}
                    compact={compact}
                    onClick={onRowClick}
                    onGutterDown={onGutterDown}
                    onRowDown={onRowDown}
                    onHover={onHover}
                    onContextMenu={onContextMenu}
                    onQuick={onQuick}
                  />
                </div>
              );
            })}
          </div>
          {isFetchingNextPage && <div className={s.loadingMore}>{t("common:loading")}</div>}
        </div>
      )}
    </div>
  );
}

const NO_BUNDLES: Bundle[] = [];

/** Another inbox tab collapsed into one row (Settings > Show other tabs at
 *  the top, Avatar inbox UI only): its newest senders, or with inline bundles
 *  its newest subjects and a chevron that opens it in place. Same grid and
 *  unread dot as a thread row. */
const FocusBundleRow = memo(function FocusBundleRow({
  bundle,
  expanded,
  selfEmails,
  photos,
  onOpen,
}: {
  bundle: Bundle;
  /** Inline bundles: open in place or not. Undefined: the row opens the tab. */
  expanded?: boolean;
  selfEmails: Set<string>;
  photos: boolean;
  onOpen: (bundle: Bundle) => void;
}) {
  const { t } = useTranslation();
  const inline = expanded !== undefined;
  const count = bundle.count ?? 0;
  const Chevron = expanded ? ChevronDown : ChevronRight;
  const Glyph = /news/i.test(bundle.name) ? Newspaper : Bell;
  return (
    <button
      type="button"
      className={s.row}
      data-bundle
      data-bundle-threads={bundleRowTargets(bundle)}
      data-unread={bundle.unread || undefined}
      aria-expanded={inline ? expanded : undefined}
      onClick={() => onOpen(bundle)}
    >
      <span className={s.unreadMark} aria-hidden="true" />
      <span className={s.face}>
        {bundle.color ? (
          <span className={s.bundleSwatch} style={{ background: bundle.color }} aria-hidden="true" />
        ) : (
          <Glyph size={16} strokeWidth={1.75} className={s.bundleIcon} aria-hidden="true" />
        )}
      </span>
      <span className={s.name}>
        <span className={s.nameText}>{bundle.name}</span>
        {count > 0 && <span className={s.count}>{formatTabCount(count)}</span>}
        {inline && <Chevron size={13} strokeWidth={1.75} className={s.bundleChevron} aria-hidden="true" />}
      </span>
      <span className={s.line}>
        {inline
          ? bundle.threads.slice(0, 3).map((th, i) => (
              <span key={th.id} className={s.bundlePart} data-unread={th.unreadCount > 0 || undefined}>
                {i > 0 && <span className={s.bundleSep} aria-hidden="true">|</span>}
                <span className={s.bundleText}>{displaySubject(th.subject) || t("inbox:pane.noSubject")}</span>
              </span>
            ))
          : (
              <BundlePeople bundle={bundle} selfEmails={selfEmails} photos={photos} />
            )}
      </span>
      <span className={s.end} />
    </button>
  );
});

// Re-export the split ids the top bar needs, so it doesn't reach into the store module twice.
export { SPLIT_IMPORTANT, SPLIT_OTHER };

const FocusRow = memo(function FocusRow({
  thread,
  active,
  checked,
  leaving,
  selfEmails,
  labelMap,
  account,
  marker,
  photos,
  showPreview,
  compact,
  onClick,
  onGutterDown,
  onRowDown,
  onHover,
  onContextMenu,
  onQuick,
}: {
  thread: ThreadSummary;
  active: boolean;
  checked: boolean;
  leaving: boolean;
  selfEmails: Set<string>;
  labelMap: Map<number, Label>;
  /** Set when rows from several accounts share the list. */
  account?: { color: string; name: string; email: string };
  /** How `account` shows (#198). A ring needs a picture, so compact rows
   *  use the stripe instead. */
  marker: AccountMarker;
  photos: boolean;
  showPreview: boolean;
  compact: boolean;
  onClick: (id: number, e: MouseEvent) => void;
  /** Checkbox press: drag to sweep a range, or a tap toggles this row. */
  onGutterDown: (id: number) => void;
  /** Row press: drag to sweep a range; a press that never moves opens it. */
  onRowDown: (id: number, e: MouseEvent) => void;
  onHover: (id: number | null) => void;
  onContextMenu: (id: number, e: MouseEvent) => void;
  onQuick: (id: number, action: "done" | "later" | "star") => void;
}) {
  const { t } = useTranslation();
  const unread = thread.unreadCount > 0;
  const who = primaryCorrespondent(thread.participants, selfEmails);
  const stop = (e: MouseEvent) => e.stopPropagation();
  const markAs = account ? (marker === "ring" && compact ? "stripe" : marker) : null;
  const accountTitle = account ? `${account.name} · ${account.email}` : undefined;
  return (
    <div
      className={s.row}
      data-fx-row={thread.id}
      data-thread-row={thread.id}
      data-active={active || undefined}
      data-checked={checked || undefined}
      data-unread={unread || undefined}
      data-leaving={leaving || undefined}
      data-compact={compact || undefined}
      onMouseDown={(e) => onRowDown(thread.id, e)}
      // Avatars are images: never start a native drag in place of a sweep.
      onDragStart={(e) => e.preventDefault()}
      onClick={(e) => onClick(thread.id, e)}
      onContextMenu={(e) => onContextMenu(thread.id, e)}
      onMouseEnter={() => onHover(thread.id)}
      onMouseLeave={() => onHover(null)}
    >
      {/* Avatar rows: the unread dot sits in front of the avatar, like the
          classic list's gutter. Compact rows keep it in the face column. */}
      {!compact && <span className={s.unreadMark} aria-hidden="true" />}
      {markAs === "stripe" && account && (
        <span className={s.accountStripe} style={{ background: account.color }} title={accountTitle} />
      )}
      <span className={s.face}>
        <span
          className={markAs === "ring" ? `${s.faceAvatar} ${s.accountRing}` : s.faceAvatar}
          style={markAs === "ring" && account ? ({ "--account-color": account.color } as CSSProperties) : undefined}
          title={markAs === "ring" ? accountTitle : undefined}
        >
          {compact ? (
            <span className={s.unreadDot} aria-hidden="true" />
          ) : who ? (
            <SenderAvatar address={who} photos={photos} />
          ) : null}
        </span>
        <button
          type="button"
          className={s.faceCheck}
          tabIndex={-1}
          aria-label={t("common:threadRow.selectSubject", { subject: displaySubject(thread.subject) || t("inbox:pane.noSubject") })}
          aria-pressed={checked}
          onMouseDown={(e) => {
            if (e.button !== 0) return;
            e.preventDefault();
            stop(e);
            onGutterDown(thread.id);
          }}
          onClick={(e) => {
            stop(e);
            if (e.detail === 0) useUi.getState().toggleSelect(thread.id);
          }}
        >
          <span className={s.check}>
            <Check size={12} strokeWidth={2.25} aria-hidden="true" />
          </span>
        </button>
      </span>

      <span className={s.name}>
        <span className={s.nameText}>{participantSummary(thread.participants, selfEmails)}</span>
        {thread.messageCount > 1 && <span className={s.count}>{thread.messageCount}</span>}
      </span>

      <span className={s.line}>
        {account && markAs === "label" && (
          <span
            className={s.accountTag}
            style={{ color: account.color, background: `color-mix(in oklab, ${account.color} 12%, transparent)` }}
            title={account.email}
          >
            <span className={s.accountDot} style={{ background: account.color }} aria-hidden="true" />
            {account.name}
          </span>
        )}
        {thread.followUpDue && (
          <span className={s.noReply} title={t("common:followUp.dueHint")}>
            {t("common:followUp.noReply")}
          </span>
        )}
        {(thread.sendFrom === "waiting" || thread.sendFrom === "server") && (
          <span className={s.sendFrom} data-waiting={thread.sendFrom === "waiting" || undefined}>
            {t(thread.sendFrom === "waiting" ? "server:badge.rowWaiting" : "server:badge.rowServer")}
          </span>
        )}
        {thread.labels.slice(0, 2).map((id) => {
          const l = labelMap.get(id);
          if (!l) return null;
          return (
            <span key={id} className={s.label} style={{ background: `${l.color}1f`, color: l.color }}>
              {l.name}
            </span>
          );
        })}
        <span className={s.subject}>{displaySubject(thread.subject) || t("inbox:pane.noSubject")}</span>
        {showPreview && <span className={s.preview}>{thread.snippet}</span>}
      </span>

      <span className={s.end}>
        <span className={s.meta}>
          {thread.hasAttachments && <Paperclip size={14} strokeWidth={1.75} aria-label={t("common:threadRow.attachment")} />}
          {thread.isStarred && (
            <Star size={14} strokeWidth={1.75} className={s.star} fill="currentColor" aria-label={t("common:threadRow.starred")} />
          )}
        </span>
        <span className={s.time}>{relativeTime(thread.lastMessageAt)}</span>
        <span className={s.actions} onClick={stop}>
          <button type="button" className={s.iconButton} title={t("common:action.done")} onClick={() => onQuick(thread.id, "done")}>
            <Check size={16} strokeWidth={1.75} aria-hidden="true" />
          </button>
          <button type="button" className={s.iconButton} title={t("common:action.snooze")} onClick={() => onQuick(thread.id, "later")}>
            <Clock size={16} strokeWidth={1.75} aria-hidden="true" />
          </button>
          <button
            type="button"
            className={s.iconButton}
            data-on={thread.isStarred || undefined}
            title={thread.isStarred ? t("common:contextMenu.unstar") : t("common:contextMenu.star")}
            onClick={() => onQuick(thread.id, "star")}
          >
            <Star size={16} strokeWidth={1.75} fill={thread.isStarred ? "currentColor" : "none"} aria-hidden="true" />
          </button>
        </span>
      </span>
    </div>
  );
});

/** Who a bundle holds (#210): the first few people in full, each with their
 *  picture so names stay apart, then "+N" for the rest of its mail. */
const BUNDLE_PEOPLE = 3;
function BundlePeople({ bundle, selfEmails, photos }: { bundle: Bundle; selfEmails: Set<string>; photos: boolean }) {
  const people = bundleSenders(bundle.threads, selfEmails).slice(0, BUNDLE_PEOPLE);
  const shown = new Set(people.map((p) => p.address.email.toLowerCase()));
  const rest = bundle.threads.filter((th) => {
    const who = primaryCorrespondent(th.participants, selfEmails);
    return !who || !shown.has(who.email.toLowerCase());
  }).length;
  return (
    <>
      {people.map((p) => (
        <span key={p.address.email} className={s.bundlePerson} data-unread={p.unread || undefined}>
          <span className={s.bundleFace}>
            <SenderAvatar address={p.address} photos={photos} />
          </span>
          <span className={s.bundleText}>{addressName(p.address)}</span>
        </span>
      ))}
      {rest > 0 && (
        <span className={s.bundleRest}>
          +{rest}
          {bundle.hasMore ? "+" : ""}
        </span>
      )}
    </>
  );
}

/** kit avatar with the sender's picture when comail has one cached. */
function SenderAvatar({ address, photos }: { address: Address; photos: boolean }) {
  const { data: src } = useSenderAvatar(address.email, photos);
  return <Avatar name={address.name || address.email} src={src ?? undefined} size="sm" />;
}
