import { displaySubject } from "../../lib/subject";
import { memo, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import type { Label, ThreadSummary } from "../../ipc/types";
import { useShortcutHint, withShortcut } from "../../keyboard/registry";
import { participantSummary, primaryCorrespondent, relativeTime } from "../../lib/format";
import { rowSendBadge } from "../../lib/server";
import { IconButton } from "../ui/Button";
import { Icon, type IconName } from "../ui/Icon";
import { Avatar } from "./Avatar";

/** Account marker shown on unified-inbox rows: edge bar color + name chip. */
export type AccountMeta = { color: string; name: string; email: string };

/** Hover/cursor row actions, mirroring the E / H / S shortcuts. */
export type QuickAction = "done" | "remind" | "star";

function ThreadRowImpl({
  thread,
  selected,
  checked,
  selectionMode,
  selfEmails,
  labelMap,
  account,
  onRowClick,
  onRowContextMenu,
  onQuickAction,
  onRowHover,
  onToggleCheck,
  onGutterDown,
  onRowDown,
  leaving,
  arriving,
  jumpHint,
  avatarUi = false,
  photos = false,
  showPreview = true,
  stacked = false,
}: {
  thread: ThreadSummary;
  selected: boolean;
  checked: boolean;
  selectionMode: boolean;
  selfEmails: Set<string>;
  labelMap?: Map<number, Label>;
  /** When set, the row shows which account the thread belongs to. */
  account?: AccountMeta;
  onRowClick: (id: number, e: MouseEvent) => void;
  /** Right-click hook: opens the row context menu at the pointer. */
  onRowContextMenu?: (id: number, e: MouseEvent) => void;
  /** Hover quick actions; when provided, they replace the timestamp on the
   *  hovered / cursored row. */
  onQuickAction?: (id: number, action: QuickAction) => void;
  /** Hover-intent hook (null on leave); the list debounces and prefetches. */
  onRowHover?: (id: number | null) => void;
  onToggleCheck: (id: number) => void;
  /** When provided, press-and-drag in the gutter starts a range sweep. */
  onGutterDown?: (id: number, e: MouseEvent) => void;
  /** When provided, press-and-drag anywhere on the row starts a range sweep;
   *  a no-move press stays a click (opens the thread). */
  onRowDown?: (id: number, e: MouseEvent) => void;
  leaving?: boolean;
  /** Freshly arrived mail: plays the drop-in + accent wash. */
  arriving?: boolean;
  /** jump-to number shown (in place of the timestamp) while ⌘/Ctrl is held */
  jumpHint?: string;
  /** Avatar inbox UI: avatar, wide sender column, larger type. */
  avatarUi?: boolean;
  /** Avatar UI only: load Gravatar photos into the avatar. */
  photos?: boolean;
  showPreview?: boolean;
  /** Three panes: a narrow list, so sender and time, subject, and preview
   *  each take a line. */
  stacked?: boolean;
}) {
  const { t } = useTranslation();
  const hint = useShortcutHint();
  const unread = thread.unreadCount > 0;
  const correspondent = avatarUi ? primaryCorrespondent(thread.participants, selfEmails) : null;

  // gutter: checkbox (selection) / unread dot / star. self-stretch keeps the
  // hit target the full row height so clicking/drag-selecting doesn't
  // require landing on the tiny dot.
  const gutter = (
    <button
      className="flex w-5 shrink-0 items-center justify-center self-stretch"
      onMouseDown={
        onGutterDown
          ? (e) => {
              if (e.button !== 0) return;
              e.preventDefault();
              e.stopPropagation();
              onGutterDown(thread.id, e);
            }
          : undefined
      }
      onClick={
        onGutterDown
          ? (e) => {
              e.stopPropagation();
              if (e.detail === 0) onToggleCheck(thread.id);
            }
          : (e) => {
              e.stopPropagation();
              onToggleCheck(thread.id);
            }
      }
      tabIndex={-1}
      aria-label={t("common:threadRow.selectSubject", { subject: displaySubject(thread.subject) || t("inbox:pane.noSubject") })}
      aria-pressed={checked}
    >
      {checked || selectionMode ? (
        <span
          className={`flex size-4 items-center justify-center rounded border ${
            checked
              ? "border-accent bg-accent text-on-accent"
              : "border-hairline-strong text-transparent"
          }`}
        >
          <Icon name="check" size={11} />
        </span>
      ) : unread ? (
        <span className={`${avatarUi ? "size-2" : "size-1.5"} rounded-full bg-info`} />
      ) : thread.isStarred && avatarUi ? (
        <StarIcon />
      ) : (
        <span className="size-2" />
      )}
    </button>
  );
  const rowProps = {
    "data-selected": selected,
    "data-checked": checked,
    "data-thread-row": thread.id,
    onMouseDown: onRowDown ? (e: MouseEvent) => onRowDown(thread.id, e) : undefined,
    onClick: (e: MouseEvent) => onRowClick(thread.id, e),
    onContextMenu: onRowContextMenu ? (e: MouseEvent) => onRowContextMenu(thread.id, e) : undefined,
    onMouseEnter: onRowHover ? () => onRowHover(thread.id) : undefined,
    onMouseLeave: onRowHover ? () => onRowHover(null) : undefined,
  };
  const motion = leaving ? "co-row-leaving" : arriving ? "co-row-arrive" : "";
  const time = (
    <span className="flex shrink-0 justify-end text-right text-xs text-ink-faint tabular-nums">
      {jumpHint ? (
        <kbd className="co-kbd">{jumpHint}</kbd>
      ) : (
        <span className={onQuickAction && !selectionMode ? "co-row-time" : undefined}>
          {relativeTime(thread.lastMessageAt)}
        </span>
      )}
      {onQuickAction && !selectionMode && !jumpHint && (
        <span className="co-row-actions items-center">
          <QuickButton
            icon="check"
            label={t("common:contextMenu.archive")}
            kbd={hint("mark-done")}
            onClick={() => onQuickAction(thread.id, "done")}
          />
          <QuickButton
            icon="clock"
            label={t("common:contextMenu.snooze")}
            kbd={hint("snooze")}
            onClick={() => onQuickAction(thread.id, "remind")}
          />
          <QuickButton
            icon="star"
            label={thread.isStarred ? t("common:contextMenu.unstar") : t("common:contextMenu.star")}
            kbd={hint("star")}
            onClick={() => onQuickAction(thread.id, "star")}
            active={thread.isStarred}
          />
        </span>
      )}
    </span>
  );

  if (stacked) {
    const who = correspondent ?? primaryCorrespondent(thread.participants, selfEmails);
    return (
      <div {...rowProps} className={`co-row flex h-full cursor-default items-stretch gap-2 pe-4 ps-2 ${motion}`}>
        {gutter}
        {avatarUi && who && (
          <span className="pt-2.5">
            <Avatar address={who} size={28} photo={photos} />
          </span>
        )}
        <div className="flex min-w-0 flex-1 flex-col justify-center gap-0.5 border-b border-hairline/60 py-2">
          <div className="flex min-w-0 items-center gap-1.5">
            <span className={`min-w-0 flex-1 truncate text-base text-ink ${unread ? "font-semibold" : "font-medium"}`}>
              {participantSummary(thread.participants, selfEmails)}
              {thread.messageCount > 1 && (
                <span className="ms-1.5 text-sm font-normal text-ink-faint tabular-nums">{thread.messageCount}</span>
              )}
            </span>
            {account && (
              <span
                className="co-row-meta size-[7px] shrink-0 rounded-full"
                style={{ background: account.color }}
                title={`${account.name} · ${account.email}`}
              />
            )}
            {thread.hasAttachments && (
              <span className="co-row-meta">
                <PaperclipIcon />
              </span>
            )}
            {thread.isStarred && (
              <span className={onQuickAction && !selectionMode ? "co-row-time" : "contents"}>
                <StarIcon />
              </span>
            )}
            {time}
          </div>
          <div className="flex min-w-0 items-center gap-1.5 text-sm">
            {thread.followUpDue && <NoReplyChip />}
            <SendStateChip thread={thread} />
            <LabelChips labels={thread.labels} labelMap={labelMap} />
            <span className={`min-w-0 truncate ${unread ? "font-medium text-ink" : "text-ink-muted"}`}>
              {displaySubject(thread.subject) || t("inbox:pane.noSubject")}
            </span>
          </div>
          {showPreview && <div className="truncate text-sm text-ink-faint">{thread.snippet}</div>}
        </div>
      </div>
    );
  }

  return (
    <div {...rowProps} className={`co-row flex h-full cursor-default items-center gap-3 pr-6 pl-6 ${motion}`}>
      {gutter}

      {avatarUi ? (
        <>
          {correspondent && (
            <Avatar address={correspondent} size={22} photo={photos} />
          )}
          <span
            className="w-48 shrink-0 truncate text-base font-medium text-ink"
          >
            {participantSummary(thread.participants, selfEmails)}
          </span>

          <span className="flex min-w-0 flex-1 items-center gap-1.5 text-base">
            {thread.isStarred && <StarIcon />}
            {thread.followUpDue && <NoReplyChip />}
            <SendStateChip thread={thread} />
            <LabelChips labels={thread.labels} labelMap={labelMap} />
            <span className="shrink-0 truncate text-ink" style={{ maxWidth: "60%" }}>
              {displaySubject(thread.subject)}
            </span>
            {thread.messageCount > 1 && (
              <span className="shrink-0 rounded border border-hairline bg-bg2 px-1 text-xs leading-[16px] text-ink-faint tabular-nums">
                {thread.messageCount}
              </span>
            )}
            {thread.hasAttachments && (
              <span className="co-row-meta">
                <PaperclipIcon />
              </span>
            )}
            {showPreview && <span className="ml-2 min-w-0 truncate text-ink-faint">{thread.snippet}</span>}
          </span>
        </>
      ) : (
        <>
          {/* Senders always read in semibold; the gutter dot marks unread. */}
          <span className="w-[200px] shrink-0 truncate text-base font-semibold text-ink">
            {participantSummary(thread.participants, selfEmails)}
            {thread.messageCount > 1 && (
              <span className="ml-1.5 text-sm font-normal text-ink-faint tabular-nums">
                {thread.messageCount}
              </span>
            )}
          </span>

          <span className="flex min-w-0 flex-1 items-center gap-1.5 text-base">
            {thread.followUpDue && <NoReplyChip />}
            <SendStateChip thread={thread} />
            <LabelChips labels={thread.labels} labelMap={labelMap} />
            <span className="min-w-0 truncate">
              <span className="text-ink">{displaySubject(thread.subject)}</span>
              {showPreview && <span className="text-ink-faint">&ensp;{thread.snippet}</span>}
            </span>
          </span>
        </>
      )}

      {account && (
        <span
          className="co-row-meta size-[7px] shrink-0 rounded-full"
          style={{ background: account.color }}
          title={`${account.name} · ${account.email}`}
        />
      )}

      {!avatarUi && thread.isStarred && (
        // Hidden with the timestamp while the quick-action star is showing.
        <span className={onQuickAction && !selectionMode ? "co-row-time" : "contents"}>
          <StarIcon />
        </span>
      )}
      {!avatarUi && thread.hasAttachments && (
        <span className="co-row-meta">
          <PaperclipIcon />
        </span>
      )}

      <span
        className={`flex w-[64px] shrink-0 justify-end text-right tabular-nums ${
          avatarUi ? "text-sm text-ink-muted uppercase" : "text-xs tracking-wide text-ink-faint uppercase"
        }`}
      >
        {jumpHint ? (
          <kbd className="co-kbd">{jumpHint}</kbd>
        ) : (
          <span className={onQuickAction && !selectionMode ? "co-row-time" : undefined}>
            {relativeTime(thread.lastMessageAt)}
          </span>
        )}
        {onQuickAction && !selectionMode && !jumpHint && (
          <span className="co-row-actions items-center">
            <QuickButton
              icon="check"
              label={t("common:contextMenu.archive")}
              kbd={hint("mark-done")}
              onClick={() => onQuickAction(thread.id, "done")}
            />
            <QuickButton
              icon="clock"
              label={t("common:contextMenu.snooze")}
              kbd={hint("snooze")}
              onClick={() => onQuickAction(thread.id, "remind")}
            />
            <QuickButton
              icon="star"
              label={thread.isStarred ? t("common:contextMenu.unstar") : t("common:contextMenu.star")}
              kbd={hint("star")}
              onClick={() => onQuickAction(thread.id, "star")}
              active={thread.isStarred}
            />
          </span>
        )}
      </span>
    </div>
  );
}

export const ThreadRow = memo(ThreadRowImpl);

function QuickButton({
  icon,
  label,
  kbd,
  onClick,
  active = false,
}: {
  icon: IconName;
  label: string;
  kbd: string;
  onClick: () => void;
  active?: boolean;
}) {
  return (
    <IconButton
      icon={icon}
      size="xs"
      label={label}
      title={withShortcut(label, kbd)}
      filled={active}
      className={active ? "!text-star" : undefined}
      tabIndex={-1}
      // The row's mousedown starts a drag-sweep and its click opens the thread;
      // keep both away from the action buttons.
      onMouseDown={(e) => e.stopPropagation()}
      onClick={(e) => {
        e.stopPropagation();
        onClick();
      }}
    />
  );
}

function PaperclipIcon() {
  const { t } = useTranslation();
  return (
    <span className="shrink-0 text-ink-faint" title={t("common:threadRow.hasAttachments")} aria-label={t("common:threadRow.attachment")}>
      <Icon name="paperclip" size={13} />
    </span>
  );
}

/** Which side sends the message queued in this thread, once a server does, and
 *  what became of it after leaving that server. */
function SendStateChip({ thread }: { thread: ThreadSummary }) {
  const { t } = useTranslation();
  const badge = rowSendBadge(thread);
  if (!badge) return null;
  const tone = { danger: "bg-danger/15 text-danger", warning: "bg-star/15 text-star", neutral: "bg-bg2 text-ink-muted" };
  return (
    <span className={`shrink-0 rounded-[4px] px-1.5 text-2xs leading-[17px] font-medium ${tone[badge.tone]}`}>
      {t(badge.key)}
    </span>
  );
}

/** "No reply": a follow-up reminder brought this thread back (#188). */
function NoReplyChip() {
  const { t } = useTranslation();
  return (
    <span
      className="shrink-0 rounded-[4px] bg-star/15 px-1.5 text-2xs leading-[17px] font-medium text-star"
      title={t("common:followUp.dueHint")}
    >
      {t("common:followUp.noReply")}
    </span>
  );
}

/** Superhuman-style label chips, placed before the subject. */
function LabelChips({ labels, labelMap }: { labels: number[]; labelMap?: Map<number, Label> }) {
  if (!labelMap || labels.length === 0) return null;
  return (
    <>
      {labels.slice(0, 3).map((id) => {
        const l = labelMap.get(id);
        if (!l) return null;
        return (
          <span
            key={id}
            className="max-w-[110px] shrink-0 truncate rounded-[4px] px-1.5 text-2xs leading-[17px] font-medium"
            style={{ background: `${l.color}24`, color: l.color }}
            title={l.name}
          >
            {l.name}
          </span>
        );
      })}
    </>
  );
}

function StarIcon() {
  const { t } = useTranslation();
  return (
    <span className="shrink-0 text-star" aria-label={t("common:threadRow.starred")}>
      <Icon name="star" size={13} filled />
    </span>
  );
}
