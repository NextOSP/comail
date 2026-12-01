import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, Clock, Paperclip, Star } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import type { Address, Label, ThreadSummary } from "../../ipc/types";
import { buildCommandContext } from "../../keyboard/context";
import { folderLeafName } from "../../lib/folders";
import { participantSummary, primaryCorrespondent, relativeTime } from "../../lib/format";
import { buildListItems } from "../../lib/listItems";
import {
  flattenThreads,
  prefetchThread,
  useAccounts,
  useFolders,
  useLabels,
  useSenderAvatar,
  useSettings,
  useThreads,
} from "../../queries/hooks";
import { SPLIT_IMPORTANT, SPLIT_OTHER, useUi } from "../../stores/ui";
import { Avatar } from "../kit/avatar/avatar";
import { Skeleton } from "../kit/skeleton/skeleton";
import s from "./focus.module.css";

const ROW = 48;
/** Classic ("compact") inbox UI: one tight line per thread, no avatar. */
const ROW_COMPACT = 36;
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
  const { data: folders } = useFolders(accountFilter);
  const photos = settings?.showSenderPhotos ?? true;
  // Settings > Appearance > Inbox UI. Classic is the compact list without
  // avatars; Avatar keeps the taller rows with sender photos or initials.
  const compact = settings?.inboxUi !== "avatar";
  const rowHeight = compact ? ROW_COMPACT : ROW;
  const selfEmails = useMemo(
    () => new Set((accounts ?? []).map((a) => a.email.toLowerCase())),
    [accounts],
  );
  const labelMap = useMemo(() => new Map((labels ?? []).map((l) => [l.id, l])), [labels]);

  const query = useThreads(view, view === "inbox" ? splitId : null, accountFilter, labelFilter, folderFilter);
  const threads = useMemo(() => flattenThreads(query.data), [query.data]);

  // Title: the folder, label, or tab being looked at.
  const activeFolder = folders?.find((f) => f.id === folderFilter);
  const title = activeFolder
    ? folderLeafName(activeFolder)
    : labelFilter != null
      ? (labels?.find((l) => l.id === labelFilter)?.name ?? t(`common:view.${view}`))
      : t(`common:view.${view}`);
  const unread = threads.reduce((n, th) => n + (th.unreadCount > 0 ? 1 : 0), 0);

  // Removals (done, snooze, trash) leave with a short slide; anything else
  // (tab switch, refetch, new mail) swaps in place.
  const [rows, setRows] = useState(threads);
  const [leaving, setLeaving] = useState<ReadonlySet<number>>(new Set());
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  useEffect(() => {
    const prev = rowsRef.current;
    const next = new Set(threads.map((th) => th.id));
    const prevIds = new Set(prev.map((th) => th.id));
    const removed = prev.filter((th) => !next.has(th.id));
    const gained = threads.some((th) => !prevIds.has(th.id));
    if (removed.length > 0 && removed.length <= 25 && !gained) {
      setLeaving(new Set(removed.map((r) => r.id)));
      const timer = setTimeout(() => {
        setLeaving(new Set());
        setRows(threads);
      }, 170);
      return () => clearTimeout(timer);
    }
    setLeaving(new Set());
    setRows(threads);
  }, [threads]);

  const items = useMemo(() => buildListItems(rows, true, [], Date.now()), [rows]);
  const itemsRef = useRef(items);
  itemsRef.current = items;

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
    // Don't force a synchronous React render on every scroll event; let
    // React batch it into the next frame. Keeps scrolling at 120Hz.
    useFlushSync: false,
  });
  // Group headers are shorter than rows, so sizes are per index: re-measure
  // whenever the items move.
  useEffect(() => virtualizer.measure(), [items, virtualizer, rowHeight]);

  // Keep the keyboard cursor on screen (also when it moved while reading, so
  // closing the reader lands back on the right row).
  useEffect(() => {
    if (selectedThreadId == null) return;
    const idx = itemsRef.current.findIndex((it) => it.kind === "thread" && it.thread.id === selectedThreadId);
    if (idx >= 0) virtualizer.scrollToIndex(idx, { align: "auto" });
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
  const onToggle = useCallback((id: number) => useUi.getState().toggleSelect(id), []);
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
  const empty = !loading && rows.length === 0;
  const selectionSet = useMemo(() => new Set(selection), [selection]);

  return (
    <div className={s.listLayer} data-hidden={hidden || undefined} aria-hidden={hidden || undefined}>
      <div className={s.listHead}>
        <h1 className={s.listTitle}>{title}</h1>
        {unread > 0 && <span className={s.listCount}>{t("common:focus.unread", { count: unread })}</span>}
      </div>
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
          <div style={{ position: "relative", height: virtualizer.getTotalSize() + 88 }}>
            {virtualItems.map((vi) => {
              const item = items[vi.index];
              if (!item) return null;
              const style = { position: "absolute", top: vi.start, left: 0, right: 0, height: vi.size } as const;
              if (item.kind === "header") {
                return (
                  <div key={`h-${item.key}`} style={style} className={s.group} data-compact={compact || undefined}>
                    {item.label}
                  </div>
                );
              }
              if (item.kind !== "thread") return null;
              const th = item.thread;
              return (
                <div key={th.id} style={style}>
                  <FocusRow
                    thread={th}
                    active={th.id === selectedThreadId}
                    checked={selectionSet.has(th.id)}
                    leaving={leaving.has(th.id)}
                    selfEmails={selfEmails}
                    labelMap={labelMap}
                    photos={photos}
                    showPreview={settings?.showMessagePreviews !== false}
                    compact={compact}
                    onClick={onRowClick}
                    onToggle={onToggle}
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

// Re-export the split ids the top bar needs, so it doesn't reach into the store module twice.
export { SPLIT_IMPORTANT, SPLIT_OTHER };

const FocusRow = memo(function FocusRow({
  thread,
  active,
  checked,
  leaving,
  selfEmails,
  labelMap,
  photos,
  showPreview,
  compact,
  onClick,
  onToggle,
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
  photos: boolean;
  showPreview: boolean;
  compact: boolean;
  onClick: (id: number, e: MouseEvent) => void;
  onToggle: (id: number) => void;
  onHover: (id: number | null) => void;
  onContextMenu: (id: number, e: MouseEvent) => void;
  onQuick: (id: number, action: "done" | "later" | "star") => void;
}) {
  const { t } = useTranslation();
  const unread = thread.unreadCount > 0;
  const who = primaryCorrespondent(thread.participants, selfEmails);
  const stop = (e: MouseEvent) => e.stopPropagation();
  return (
    <div
      className={s.row}
      data-fx-row={thread.id}
      data-active={active || undefined}
      data-checked={checked || undefined}
      data-unread={unread || undefined}
      data-leaving={leaving || undefined}
      data-compact={compact || undefined}
      onClick={(e) => onClick(thread.id, e)}
      onContextMenu={(e) => onContextMenu(thread.id, e)}
      onMouseEnter={() => onHover(thread.id)}
      onMouseLeave={() => onHover(null)}
    >
      <span className={s.face}>
        <span className={s.faceAvatar}>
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
          aria-label={checked ? t("common:threadRow.deselect") : t("common:threadRow.select")}
          onClick={(e) => {
            stop(e);
            onToggle(thread.id);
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
        {thread.labels.slice(0, 2).map((id) => {
          const l = labelMap.get(id);
          if (!l) return null;
          return (
            <span key={id} className={s.label} style={{ background: `${l.color}1f`, color: l.color }}>
              {l.name}
            </span>
          );
        })}
        <span className={s.subject}>{thread.subject || t("inbox:pane.noSubject")}</span>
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

/** kit avatar with the sender's picture when comail has one cached. */
function SenderAvatar({ address, photos }: { address: Address; photos: boolean }) {
  const { data: src } = useSenderAvatar(address.email, photos);
  return <Avatar name={address.name || address.email} src={src ?? undefined} size="sm" />;
}
