import { displaySubject } from "../../lib/subject";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Check, Clock, Paperclip, Star } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import type { Address, Label, ThreadSummary } from "../../ipc/types";
import { buildCommandContext } from "../../keyboard/context";
import { participantSummary, primaryCorrespondent, relativeTime } from "../../lib/format";
import { buildListItems, type SectionHeader } from "../../lib/listItems";
import { prefetchThread, useSenderAvatar } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import { Avatar } from "../kit/avatar/avatar";
import { Kbd } from "../kit/kbd/kbd";
import s from "./search.module.css";

const ROW = 48;
const GROUP = 36;

/**
 * BETA search results: the Focus inbox's flat one-line rows (hover tint,
 * violet cursor tint and left bar) over the same shared cursor, selection and
 * context-menu store the classic ThreadList uses, so J/K, Enter, X, ⌘1..9 and
 * every triage key behave the same. Selection actions live in the command bar,
 * so there is no bulk bar or contact pane here.
 */
export function SearchResults({
  threads,
  sections,
  selfEmails,
  labelMap,
  jumpHints,
  photos,
  showPreviews,
}: {
  threads: ThreadSummary[];
  sections?: ReadonlyMap<number, SectionHeader>;
  selfEmails: Set<string>;
  labelMap: Map<number, Label>;
  /** ⌘/Ctrl held: show each of the first nine rows' jump number. */
  jumpHints: boolean;
  photos: boolean;
  showPreviews: boolean;
}) {
  const selectedThreadId = useUi((st) => st.selectedThreadId);
  const selectedIndex = useUi((st) => st.selectedIndex);
  const selection = useUi((st) => st.selection);
  const selectThread = useUi((st) => st.selectThread);

  // Removals (done, snooze, trash) leave with a short slide; anything else
  // (a new query, a refetch) swaps in place.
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

  const items = useMemo(() => buildListItems(rows, false, [], Date.now(), sections), [rows, sections]);
  const itemsRef = useRef(items);
  itemsRef.current = items;

  const jumpNumbers = useMemo(() => {
    if (!jumpHints) return null;
    const m = new Map<number, string>();
    rows.slice(0, 9).forEach((r, i) => m.set(r.id, String(i + 1)));
    return m;
  }, [jumpHints, rows]);

  // Keep a valid cursor as the list changes.
  useEffect(() => {
    if (threads.length === 0) return;
    if (selectedThreadId == null || !threads.some((th) => th.id === selectedThreadId)) {
      const idx = Math.min(selectedIndex, threads.length - 1);
      selectThread(idx, threads[idx]?.id ?? null);
    } else {
      const idx = threads.findIndex((th) => th.id === selectedThreadId);
      if (idx >= 0 && idx !== selectedIndex) selectThread(idx, selectedThreadId);
    }
  }, [threads, selectedThreadId, selectedIndex, selectThread]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => (itemsRef.current[i]?.kind === "header" ? GROUP : ROW),
    overscan: 12,
  });
  // Headers are shorter than rows, so sizes are per index: re-measure when the items move.
  useEffect(() => virtualizer.measure(), [items, virtualizer]);

  // Keep the keyboard cursor on screen.
  useEffect(() => {
    if (selectedThreadId == null) return;
    const idx = itemsRef.current.findIndex((it) => it.kind === "thread" && it.thread.id === selectedThreadId);
    if (idx >= 0) virtualizer.scrollToIndex(idx, { align: "auto" });
  }, [selectedThreadId, virtualizer]);

  // Hover intent warms the thread cache so a click paints from cache.
  const hoverTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onHover = useCallback((id: number | null) => {
    if (hoverTimer.current) clearTimeout(hoverTimer.current);
    hoverTimer.current = id == null ? null : setTimeout(() => prefetchThread(id), 80);
  }, []);
  useEffect(
    () => () => {
      if (hoverTimer.current) clearTimeout(hoverTimer.current);
    },
    [],
  );
  useEffect(() => {
    if (selectedThreadId != null) prefetchThread(selectedThreadId);
  }, [selectedThreadId]);

  // Shift = range, Cmd/Ctrl = toggle one, plain = open.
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

  const selectionSet = useMemo(() => new Set(selection), [selection]);
  const virtualItems = virtualizer.getVirtualItems();

  return (
    <div className={s.results}>
      <div ref={scrollRef} className={s.scroller} data-selecting={selection.length > 0 || undefined}>
        {/* The extra 88px lets the last row scroll clear of the command bar. */}
        <div style={{ position: "relative", height: virtualizer.getTotalSize() + 88 }}>
          {virtualItems.map((vi) => {
            const item = items[vi.index];
            if (!item) return null;
            const style = { position: "absolute", top: vi.start, left: 0, right: 0, height: vi.size } as const;
            if (item.kind === "header") {
              return (
                <div key={`h-${item.key}`} style={style} className={s.group}>
                  <span>{item.label}</span>
                  {item.subtitle && <span className={s.groupSub}>{item.subtitle}</span>}
                </div>
              );
            }
            if (item.kind !== "thread") return null;
            const th = item.thread;
            return (
              <div key={th.id} style={style}>
                <ResultRow
                  thread={th}
                  active={th.id === selectedThreadId}
                  checked={selectionSet.has(th.id)}
                  leaving={leaving.has(th.id)}
                  jump={jumpNumbers?.get(th.id)}
                  selfEmails={selfEmails}
                  labelMap={labelMap}
                  photos={photos}
                  showPreviews={showPreviews}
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
      </div>
    </div>
  );
}

const ResultRow = memo(function ResultRow({
  thread,
  active,
  checked,
  leaving,
  jump,
  selfEmails,
  labelMap,
  photos,
  showPreviews,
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
  jump?: string;
  selfEmails: Set<string>;
  labelMap: Map<number, Label>;
  photos: boolean;
  showPreviews: boolean;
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
      data-active={active || undefined}
      data-checked={checked || undefined}
      data-unread={unread || undefined}
      data-leaving={leaving || undefined}
      onClick={(e) => onClick(thread.id, e)}
      onContextMenu={(e) => onContextMenu(thread.id, e)}
      onMouseEnter={() => onHover(thread.id)}
      onMouseLeave={() => onHover(null)}
    >
      <span className={s.face}>
        <span className={s.faceAvatar}>{who ? <SenderAvatar address={who} photos={photos} /> : null}</span>
        <button
          type="button"
          className={s.faceCheck}
          tabIndex={-1}
          aria-label={t("common:threadRow.selectSubject", { subject: displaySubject(thread.subject) || t("inbox:pane.noSubject") })}
          aria-pressed={checked}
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
        <span className={s.subject}>{displaySubject(thread.subject) || t("inbox:pane.noSubject")}</span>
        {showPreviews && <span className={s.preview}>{thread.snippet}</span>}
      </span>

      <span className={s.end}>
        {jump ? (
          <span className={s.jump}>
            <Kbd keys={["mod", jump]} size="sm" />
          </span>
        ) : (
          <>
            <span className={s.meta}>
              {thread.hasAttachments && (
                <Paperclip size={14} strokeWidth={1.75} aria-label={t("common:threadRow.attachment")} />
              )}
              {thread.isStarred && (
                <Star size={14} strokeWidth={1.75} className={s.star} fill="currentColor" aria-label={t("common:threadRow.starred")} />
              )}
            </span>
            <span className={s.time}>{relativeTime(thread.lastMessageAt)}</span>
          </>
        )}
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
