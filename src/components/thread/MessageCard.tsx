import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useReducedMotion } from "motion/react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import { MOCK_MODE } from "../../ipc/mock";
import { useSettings } from "../../queries/hooks";
import { useUi } from "../../stores/ui";
import type { Address, AttachmentMeta, MessageDetail } from "../../ipc/types";
import { opensLine } from "../../lib/opens";
import { addressName, formatSize, longTime, relativeTime } from "../../lib/format";
import { adaptDocumentForDarkMode, fixInvisibleText, fixUnreadableOnDark, prefersLightPage } from "../../lib/emailDark";
import {
  splitQuotedHtml,
  splitQuotedTail,
  stripQuoteMarkers,
  trimTrailingEmptyHtml,
} from "../../lib/quotes";
import { emailFrameHeight, FRAME_MAX_PX, pinViewportUnits } from "../../lib/emailFrame";
import { scheduledBadge, serverStillSends } from "../../lib/server";
import { useServerStatus } from "../../queries/server";
import { InviteCard } from "../calendar/InviteCard";
import { MessageTranslate } from "./MessageTranslate";
import { SendHereDialog } from "./SendHereDialog";
import {
  dispatchKeyboardEvent,
  installFrameMouseNav,
  reclaimIframeFocus,
} from "../../keyboard/registry";
import { ContentThumb } from "./viewer/ContentThumb";
import { Icon } from "../ui/Icon";
import { Avatar } from "../inbox/Avatar";
import { useBetaUi, useKitReader } from "../../lib/betaUi";
import { Button, IconButton } from "../ui/Button";
import { Badge, type BadgeTone } from "../kit/badge/badge";
import { CopyGlyph } from "../kit/copy-button/copy-button";
import { Skeleton } from "../kit/skeleton/skeleton";
import s from "./thread.module.css";
import { dateLocale } from "../../lib/dateLocale";

/** Clean, vertically-centered three-dot glyph for the "show trimmed content"
 *  toggle (the raw "⋯" character renders as a cramped, off-center box). */
function DotsIcon() {
  return <Icon name="dots" size={16} filled />;
}

async function openAttachment(a: AttachmentMeta) {
  const { pushToast } = useUi.getState();
  try {
    await call("open_attachment", { attachmentId: a.id });
    if (MOCK_MODE) {
      pushToast({
        kind: "info",
        message: i18n.t("thread:attachment.openMock", {
          name: a.filename ?? i18n.t("thread:attachment.fallbackName"),
        }),
      });
      return;
    }
  } catch (e) {
    pushToast({ kind: "error", message: i18n.t("thread:attachment.openFailed", { detail: errorMessage(e) }) });
  }
}

export function MessageCard({
  message,
  expanded,
  focused,
  onToggle,
  onEditDraft,
  onDeleteDraft,
}: {
  message: MessageDetail;
  expanded: boolean;
  focused: boolean;
  onToggle: () => void;
  /** `copy` leaves the draft as it is and edits a new one. */
  onEditDraft?: (copy: boolean) => void;
  onDeleteDraft?: () => void;
}) {
  const { t } = useTranslation();
  const ref = useRef<HTMLDivElement>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const lastUndo = useUi((s) => s.lastUndo);
  const atServer = serverStillSends(message, useServerStatus().data?.state);
  const [sendHere, setSendHere] = useState(false);
  const sendUnconfirmed = !atServer && message.sendState === "unconfirmed";
  const notSent = message.isDraft && message.sendState === "not_sent";
  const filing = message.sendState === "filing" ? t("thread:sentCopyPending") : null;
  const sendAccepted = message.sendState === "accepted";
  const showSendNotice =
    message.isDraft && !atServer && (message.sendState === "failed" || notSent || sendUnconfirmed || sendAccepted);
  const sendError = notSent || sendUnconfirmed || sendAccepted ? undefined : message.sendError;
  const sendTitle = sendUnconfirmed
    ? t("thread:sendUnconfirmedTitle")
    : sendAccepted
      ? t("thread:sendAcceptedTitle")
      : t("thread:sendFailedTitle");
  const sendHint = sendUnconfirmed
    ? t("thread:sendUnconfirmedHint")
    : sendAccepted
      ? t("thread:sendAcceptedHint")
      : notSent
        ? t("server:notSent.body")
      : t("thread:sendFailedHint");
  // Draft queued in the undo-send window reads "Sending…", not "Draft".
  const isSendPending =
    message.isDraft &&
    !showSendNotice &&
    !atServer &&
    (message.sendState === "sending" ||
      (lastUndo?.type === "send" && lastUndo.reopen.draftId === message.id));
  // A send scheduled past the undo window shows when it goes out (#178).
  const scheduled = message.isDraft && message.sendState === "queued"
    ? scheduledBadge(message.sendFrom, message.sendAt, Date.now())
    : null;
  const sendTime = message.sendAt == null ? null : new Date(message.sendAt).toLocaleString(dateLocale(), {
    weekday: "short",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
  const draftBadge = atServer === "maybe"
    ? t("server:maySend.badge")
    : atServer
    ? sendTime ? t("server:badge.scheduledServer", { when: sendTime }) : t("server:badge.rowServer")
    : sendUnconfirmed || sendAccepted
    ? sendTitle
    : showSendNotice
      ? t(notSent ? "server:notSent.badge" : "thread:sendFailedBadge")
      : isSendPending
        ? t("thread:sendingBadge")
        : scheduled != null
          ? t(scheduled === "scheduled" ? "thread:scheduledBadge" : `server:badge.${scheduled}`, {
              when: sendTime,
            })
          : t("thread:draftBadge");

  useEffect(() => {
    // Only follow the keyboard cursor into view; pointer selection (hover/click)
    // must not scroll, or the view would jump as the mouse crosses messages.
    if (focused && useUi.getState().messageCursorSource === "keyboard") {
      ref.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }
  }, [focused]);

  const files = message.attachments.filter((a) => !a.isInline);
  const hasFile = files.length > 0;
  const opens = message.isDraft ? null : opensLine(message.opens);
  const recipients = message.to.map(addressName).join(", ") || "-";
  // The backend sets `via` only when the transmitting party (Sender:,
  // Return-Path or DKIM d=) does NOT align with the From: domain - mailing
  // lists, ESPs, send-on-behalf, and mail whose From: is spoofed.
  const viaDomain = message.via ? (message.via.split("@")[1] ?? message.via) : null;
  // The kit cards, unless the classic thread style is chosen (see useKitReader).
  const kit = useKitReader();
  const betaPhotos = useSettings().data?.showSenderPhotos ?? true;
  const draftTone: BadgeTone = showSendNotice ? "danger" : isSendPending ? "info" : "neutral";
  const editLabel = atServer
    ? "server:atServer.action"
    : sendUnconfirmed
    ? "thread:copyDraft"
    : message.sendState === "queued" ? "thread:editQueuedDraft" : "thread:editDraft";
  const onCollapsedClick =
    message.isDraft && !isSendPending && !message.sendState && onEditDraft ? () => onEditDraft(false) : onToggle;
  const editDraft = () => (atServer ? setSendHere(true) : onEditDraft?.(false));
  const sendHereDialog = sendHere && (
    <SendHereDialog certain={atServer === "yes"} onClose={() => setSendHere(false)} onCopy={() => onEditDraft?.(true)} />
  );
  if (!expanded && kit) {
    // BETA: the collapsed message is its own kit card (thread.module.css).
    return (
      <div
        ref={ref}
        data-msg-focused={focused || undefined}
        data-msg-collapsed
        className={s.row}
        onClick={onCollapsedClick}
      >
        <Avatar address={message.from} size={26} photo={betaPhotos} className="shrink-0" />
        <span className={s.rowName}>{addressName(message.from)}</span>
        <span className={s.rowSnippet}>
          {filing && <Badge size="sm" tone="neutral">{filing}</Badge>}
          {message.isDraft && (
            <Badge size="sm" tone={draftTone}>
              {draftBadge}
            </Badge>
          )}
          <span className={s.rowSnippetText}>{message.snippet}</span>
        </span>
        {hasFile && <PaperclipIcon className={s.clip} />}
        <span className={s.rowTime}>{relativeTime(message.date)}</span>
      </div>
    );
  }
  if (!expanded) {
    return (
      <div
        ref={ref}
        data-msg-focused={focused || undefined}
        data-msg-collapsed
        // Classic: a flat one-line row; the reply target carries the same left
        // accent bar as the list's cursor row.
        data-selected={focused}
        className="co-row flex cursor-pointer items-baseline gap-4 rounded-[4px] px-5 py-2.5"
        onClick={onCollapsedClick}
      >
        <span className="w-40 shrink-0 truncate text-base font-medium text-ink">
          {addressName(message.from)}
        </span>
        <span className="min-w-0 flex-1 truncate text-base text-ink-faint">
          {filing && `${filing} · `}{message.isDraft ? `${draftBadge} · ` : ""}
          {message.snippet}
        </span>
        {hasFile && <PaperclipIcon className="self-center" />}
        <span className="shrink-0 text-xs tracking-wide text-ink-faint uppercase tabular-nums">{relativeTime(message.date)}</span>
      </div>
    );
  }

  // The sender's name opens the header details too, not only "to …" (#187):
  // that's where people look for who exactly wrote. Doesn't collapse the card.
  const toggleDetails = (e: React.MouseEvent) => {
    e.stopPropagation();
    setDetailsOpen((v) => !v);
  };

  const openPreview = (i: number) =>
    useUi.getState().set({
      attachmentPreview: {
        items: files,
        index: i,
        from: message.from,
        date: message.date,
        subject: message.subject,
      },
    });

  if (kit) {
    // BETA: the open message renders its own kit card instead of the classic
    // hairline article, so beta.css no longer has to override it.
    return (
      <article ref={ref} data-msg-focused={focused || undefined} className={`co-fade-in ${s.card}`}>
        <header className={s.head} onClick={onToggle}>
          <Avatar address={message.from} size={36} photo={betaPhotos} className="shrink-0" />
          <div className={s.headMain}>
            <div className={s.headLine}>
              <button
                type="button"
                className={`${s.sender} ${s.senderButton}`}
                title={message.from?.email ?? undefined}
                aria-expanded={detailsOpen}
                onClick={toggleDetails}
              >
                {addressName(message.from)}
              </button>
              <button
                type="button"
                className={s.recipients}
                title={t("thread:details.toggle")}
                aria-expanded={detailsOpen}
                onClick={(e) => {
                  e.stopPropagation();
                  setDetailsOpen((v) => !v);
                }}
              >
                <span className={s.recipientsText}>
                  {t("thread:msgTo")} {recipients}
                  {message.cc.length > 0 && <> · {t("thread:msgCc")} {message.cc.map(addressName).join(", ")}</>}
                </span>
                <span className={s.chevron} data-open={detailsOpen || undefined}>
                  <Icon name="chevronDown" size={11} />
                </span>
              </button>
              {filing && <Badge size="sm" tone="neutral">{filing}</Badge>}
              {message.isDraft && (
                <Badge
                  size="sm"
                  tone={draftTone}
                  title={sendError ?? draftBadge}
                  className="min-w-0 max-w-full"
                >
                  <span className="truncate leading-normal">{draftBadge}</span>
                </Badge>
              )}
            </div>
            <div className={s.address} title={message.from.email}>
              {message.from.email}
              {viaDomain && <> · {t("thread:details.via")} {viaDomain}</>}
            </div>
            {opens && <div className={s.address} title={opens.title}>{opens.text}</div>}
          </div>
          <div className={s.headSide}>
            {message.isDraft && !isSendPending && onEditDraft && (
              <Button
                size="sm"
                variant="secondary"
                icon="edit"
                onClick={(event) => {
                  event.stopPropagation();
                  editDraft();
                }}
              >
                {t(editLabel)}
              </Button>
            )}
            {message.isDraft && !isSendPending && onDeleteDraft && (
              <IconButton
                icon="trash"
                label={t("thread:deleteDraft")}
                onClick={(event) => {
                  event.stopPropagation();
                  onDeleteDraft();
                }}
              />
            )}
            {hasFile && <PaperclipIcon className={s.clip} />}
            <time className={s.time}>{longTime(message.date)}</time>
          </div>
        </header>

        {detailsOpen && <MessageDetails message={message} viaDomain={viaDomain} />}

        <div className={s.body}>
          {sendHereDialog}
          {atServer && (
            <aside className={s.notice}>
              <div className={s.noticeTitle}>{t(`server:${atServer === "yes" ? "atServer" : "maySend"}.title`)}</div>
              <div>{t(`server:${atServer === "yes" ? "atServer" : "maySend"}.body`)}</div>
            </aside>
          )}
          {showSendNotice && (
            <aside className={`${s.notice} ${s.noticeDanger}`}>
              <div className={s.noticeTitle}>{sendTitle}</div>
              <div>{sendHint}</div>
              {sendError && <div className={s.noticeHint}>{sendError}</div>}
            </aside>
          )}
          <InviteCard messageId={message.id} />
          {message.verificationCode && (
            <div className={s.code}>
              <span>{t("thread:verificationCode.found")}</span>
              <span className={s.codeValue}>{message.verificationCode}</span>
              <Button
                size="sm"
                variant="secondary"
                icon="copy"
                onClick={() =>
                  void copyToClipboard(message.verificationCode!, t("thread:verificationCode.copied"))
                }
              >
                {t("thread:verificationCode.copy")}
              </Button>
            </div>
          )}
          <MessageTranslate message={message}>
            <MessageBody message={message} />
          </MessageTranslate>
          {message.automationNote && (
            <aside className={`${s.notice} ${s.noticeAccent}`}>
              <div className={s.noticeTitle}>{t("thread:automationNote")}</div>
              <div className={s.preWrap}>{message.automationNote}</div>
            </aside>
          )}
        </div>

        {files.length > 0 && (
          <footer className={s.files}>
            {files.map((a, i) => {
              const size = formatSize(a.size);
              return (
                <button
                  key={a.id}
                  type="button"
                  className={s.file}
                  title={`${t("thread:attachment.view")}${a.mimeType ? ` · ${a.mimeType}` : ""} · ${t("thread:attachment.openExternalHint")}`}
                  aria-label={`${t("thread:attachment.view")}: ${a.filename ?? t("thread:attachment.fallbackName")}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    if (e.altKey) void openAttachment(a);
                    else openPreview(i);
                  }}
                  onAuxClick={(e) => {
                    if (e.button === 1) {
                      e.stopPropagation();
                      void openAttachment(a);
                    }
                  }}
                >
                  <ContentThumb attachment={a} width={36} height={44} />
                  <span className={s.fileText}>
                    <span className={s.fileName}>{a.filename ?? t("thread:attachment.fallbackName")}</span>
                    <span className={s.fileMeta}>{size}</span>
                  </span>
                  <span className={s.fileEye}>
                    <Icon name="eye" size={15} />
                  </span>
                </button>
              );
            })}
          </footer>
        )}
      </article>
    );
  }

  return (
    <article
      ref={ref}
      data-msg-focused={focused || undefined}
      // A soft, borderless card. The selected message (reply target) carries
      // a left accent bar, like the cursor row in the inbox.
      className={`co-fade-in co-msg-card relative my-1 overflow-hidden rounded-[4px] ${
        focused
          ? "before:absolute before:inset-y-0 before:left-0 before:w-[3px] before:bg-accent"
          : ""
      }`}
    >
      <header
        className="flex cursor-default items-start justify-between gap-3 px-5 pt-4 pb-3"
        onClick={onToggle}
      >
        <div className="min-w-0">
          <div className="flex flex-wrap items-baseline gap-x-1.5 gap-y-0.5">
            <button
              type="button"
              className="cursor-pointer text-md font-semibold text-ink hover:underline"
              title={message.from?.email ?? undefined}
              aria-expanded={detailsOpen}
              onClick={toggleDetails}
            >
              {addressName(message.from)}
            </button>
            <button
              type="button"
              className="flex min-w-0 cursor-pointer items-baseline gap-1 text-base text-ink-faint transition-colors hover:text-ink"
              title={t("thread:details.toggle")}
              aria-expanded={detailsOpen}
              onClick={(e) => {
                e.stopPropagation();
                setDetailsOpen((v) => !v);
              }}
            >
              <span className="truncate">
                {t("thread:msgTo")} {recipients}
                {message.cc.length > 0 && <> · {t("thread:msgCc")} {message.cc.map(addressName).join(", ")}</>}
              </span>
              <Icon
                name="chevronDown"
                size={11}
                className={`shrink-0 self-center transition-transform ${detailsOpen ? "rotate-180" : ""}`}
              />
            </button>
            {filing && <Badge size="sm" tone="neutral">{filing}</Badge>}
            {message.isDraft && (
              <span
                className={`rounded px-1.5 text-2xs font-semibold tracking-wide uppercase ${
                  showSendNotice
                    ? "bg-danger/15 text-danger"
                    : isSendPending
                      ? "bg-bg2 text-accent"
                      : "bg-bg2 text-ink-faint"
                }`}
                title={sendError ?? draftBadge}
              >
                {draftBadge}
              </span>
            )}
          </div>
          <div className="mt-0.5 truncate text-xs text-ink-faint" title={message.from.email}>
            {message.from.email}
            {viaDomain && <> · {t("thread:details.via")} {viaDomain}</>}
          </div>
          {opens && <div className="mt-0.5 truncate text-xs text-ink-faint" title={opens.title}>{opens.text}</div>}
        </div>
        <div className="flex shrink-0 items-center gap-2 pt-0.5">
          {message.isDraft && !isSendPending && onEditDraft && (
            <button
              type="button"
              className="rounded-control border border-hairline px-2 py-1 text-xs font-medium text-accent hover:border-accent/50 hover:bg-bg2"
              onClick={(event) => {
                event.stopPropagation();
                editDraft();
              }}
            >
              {t(editLabel)}
            </button>
          )}
          {message.isDraft && !isSendPending && onDeleteDraft && (
            <IconButton
              icon="trash"
              label={t("thread:deleteDraft")}
              onClick={(event) => {
                event.stopPropagation();
                onDeleteDraft();
              }}
            />
          )}
          {hasFile && <PaperclipIcon />}
          <time className="text-xs whitespace-nowrap text-ink-faint">{longTime(message.date)}</time>
        </div>
      </header>

      {detailsOpen && <MessageDetails message={message} viaDomain={viaDomain} />}

      <div className="px-5 pb-4 select-text">
        {sendHereDialog}
        {atServer && (
          <aside className="mb-4 rounded-control border border-hairline bg-bg2 px-3.5 py-3 text-base leading-relaxed text-ink">
            <div className="font-medium">{t(`server:${atServer === "yes" ? "atServer" : "maySend"}.title`)}</div>
            <div className="text-ink-muted">{t(`server:${atServer === "yes" ? "atServer" : "maySend"}.body`)}</div>
          </aside>
        )}
        {showSendNotice && (
          <aside className="mb-4 rounded-control border border-danger/30 bg-danger/5 px-3.5 py-3 text-base leading-relaxed text-ink">
            <div className="mb-1 text-2xs font-semibold tracking-[0.1em] text-danger uppercase">
              {sendTitle}
            </div>
            <div>{sendHint}</div>
            {sendError && (
              <div className="mt-1 text-sm text-ink-faint">{sendError}</div>
            )}
          </aside>
        )}
        <InviteCard messageId={message.id} />
        {message.verificationCode && (
          <div className="mb-3 flex items-center gap-2.5 text-[12.5px] text-ink-muted">
            <span>{t("thread:verificationCode.found")}</span>
            <span className="font-mono text-[14px] font-semibold tracking-[0.12em] text-ink">
              {message.verificationCode}
            </span>
            <Button
              size="sm"
              variant="secondary"
              icon="copy"
              onClick={() =>
                void copyToClipboard(
                  message.verificationCode!,
                  t("thread:verificationCode.copied"),
                )
              }
            >
              {t("thread:verificationCode.copy")}
            </Button>
          </div>
        )}
        <MessageBody message={message} />
        {message.automationNote && (
          <aside className="mt-4 rounded-control border border-accent/25 bg-accent/5 px-3.5 py-3 text-base leading-relaxed text-ink">
            <div className="mb-1 text-2xs font-semibold tracking-[0.1em] text-accent uppercase">
              {t("thread:automationNote")}
            </div>
            <div className="whitespace-pre-wrap">{message.automationNote}</div>
          </aside>
        )}
      </div>

      {files.length > 0 && (
        <footer className="flex flex-wrap gap-2 px-5 pb-4">
          {files.map((a, i) => {
              const size = formatSize(a.size);
              return (
                <button
                  key={a.id}
                  type="button"
                  className="group flex max-w-[16rem] cursor-pointer items-center gap-2.5 rounded-card border border-hairline bg-bg1 py-1.5 pl-1.5 pr-2.5 text-left transition-colors hover:border-accent/40 hover:bg-bg2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent/40"
                  title={`${t("thread:attachment.view")}${a.mimeType ? ` · ${a.mimeType}` : ""} · ${t("thread:attachment.openExternalHint")}`}
                  aria-label={`${t("thread:attachment.view")}: ${a.filename ?? t("thread:attachment.fallbackName")}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    // Plain click = safe in-app preview; Alt/middle-click keeps
                    // the old "open in the OS app" behavior.
                    if (e.altKey) void openAttachment(a);
                    else
                      useUi.getState().set({
                        attachmentPreview: {
                          items: files,
                          index: i,
                          from: message.from,
                          date: message.date,
                          subject: message.subject,
                        },
                      });
                  }}
                  onAuxClick={(e) => {
                    if (e.button === 1) {
                      e.stopPropagation();
                      void openAttachment(a);
                    }
                  }}
                >
                  {/* Image thumbnail, or the colored file-type badge. */}
                  <ContentThumb attachment={a} width={36} height={44} />
                  <span className="flex min-w-0 flex-col">
                    <span className="truncate text-base font-medium leading-tight text-ink">
                      {a.filename ?? t("thread:attachment.fallbackName")}
                    </span>
                    {/* Size only: the badge (or image thumbnail) and the
                        extension already say what kind of file it is. */}
                    <span className="mt-0.5 truncate text-xs leading-tight text-ink-faint">{size}</span>
                  </span>
                  {/* Explicit "view" affordance so the card reads as openable. */}
                  <Icon
                    name="eye"
                    size={15}
                    className="ml-auto shrink-0 text-ink-faint opacity-40 transition-opacity group-hover:opacity-100 group-hover:text-accent group-focus-visible:opacity-100"
                  />
                </button>
              );
            })}
        </footer>
      )}
    </article>
  );
}

/** Writes to the clipboard and confirms with a toast; surfaces the rare
 *  failure rather than silently dropping the copy. */
async function copyToClipboard(text: string, confirmation: string) {
  const { pushToast } = useUi.getState();
  try {
    await navigator.clipboard.writeText(text);
    pushToast({ kind: "info", message: confirmation });
  } catch {
    pushToast({ kind: "error", message: i18n.t("thread:details.copyFailed") });
  }
}

/** One recipient rendered as a copy-to-clipboard pill: display name plus the
 *  faint address, clicking copies the bare email. A transient check confirms
 *  the copy in place so it reads even with the toast off-screen. */
/** "Find all email from/to this person" (#207): a search for the address,
 *  with the results ready for the keyboard. */
function FindByContact({ address, role }: { address: Address; role: "from" | "to" }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const label = t(role === "from" ? "thread:details.findFrom" : "thread:details.findTo", {
    name: addressName(address),
  });
  return (
    <button
      type="button"
      className={beta ? s.addrFind : "inline-flex size-6 shrink-0 items-center justify-center rounded-control text-ink-faint opacity-0 transition-[opacity,color] group-hover/addr:opacity-100 hover:bg-bg2 hover:text-ink focus-visible:opacity-100"}
      title={label}
      aria-label={label}
      onClick={(e) => {
        e.stopPropagation();
        useUi.getState().openSearch({ query: `${role}:${address.email}`, focusList: true });
      }}
    >
      <Icon name="search" size={12} />
    </button>
  );
}

function AddressChip({ address, role }: { address: Address; role: "from" | "to" }) {
  return (
    <span className="co-addr group/addr inline-flex max-w-full items-center gap-0.5">
      <AddressCopyChip address={address} />
      <FindByContact address={address} role={role} />
    </span>
  );
}

function AddressCopyChip({ address }: { address: Address }) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const name = addressName(address);
  // Skip the faint email when the "name" is already just the email localpart.
  const showEmail = name.toLowerCase() !== address.email.toLowerCase();
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const beta = useBetaUi();
  const reduce = useReducedMotion() ?? false;
  const copy = (e: React.MouseEvent) => {
    e.stopPropagation();
    void copyToClipboard(address.email, t("thread:details.copied", { value: address.email }));
    window.clearTimeout(timer.current);
    setCopied(true);
    timer.current = window.setTimeout(() => setCopied(false), 1200);
  };
  if (beta) {
    return (
      <button
        type="button"
        className={s.addr}
        title={`${addressLine(address)} · ${t("thread:details.copyAddress")}`}
        onClick={copy}
      >
        <span className={s.addrName}>{name}</span>
        {showEmail && <span className={s.addrEmail}>{address.email}</span>}
        <span className={s.addrGlyph} data-on={copied || undefined}>
          <CopyGlyph state={copied ? "copied" : "idle"} size={12} reduced={reduce} />
        </span>
      </button>
    );
  }
  return (
    <button
      type="button"
      className="group inline-flex max-w-full items-center gap-1.5 rounded-control px-1.5 py-0.5 text-xs transition-colors hover:bg-bg2"
      title={`${addressLine(address)} · ${t("thread:details.copyAddress")}`}
      onClick={(e) => {
        e.stopPropagation();
        void copyToClipboard(address.email, t("thread:details.copied", { value: address.email }));
        window.clearTimeout(timer.current);
        setCopied(true);
        timer.current = window.setTimeout(() => setCopied(false), 1200);
      }}
    >
      <span className="shrink-0 font-medium text-ink">{name}</span>
      {showEmail && <span className="min-w-0 truncate text-ink-faint">{address.email}</span>}
      {copied ? (
        <Icon name="check" size={12} className="shrink-0 text-accent" />
      ) : (
        <Icon
          name="copy"
          size={12}
          className="shrink-0 text-ink-faint opacity-0 transition-opacity group-hover:opacity-100"
        />
      )}
    </button>
  );
}

/** A row of recipient chips with a trailing "copy all" when there's more than
 *  one address to grab in a single click. */
function AddressRow({ addresses, role }: { addresses: Address[]; role: "from" | "to" }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  if (addresses.length === 0) return <span className={beta ? s.dash : "text-ink-faint"}>-</span>;
  if (beta) {
    return (
      <div className={s.addrRow}>
        {addresses.map((a, i) => (
          <AddressChip key={`${a.email}-${i}`} address={a} role={role} />
        ))}
        {addresses.length > 1 && (
          <Button
            size="sm"
            variant="ghost"
            icon="copy"
            title={t("thread:details.copyAllHint")}
            onClick={(e) => {
              e.stopPropagation();
              const joined = addresses.map((a) => a.email).join(", ");
              void copyToClipboard(joined, t("thread:details.copiedAll", { count: addresses.length }));
            }}
          >
            {t("thread:details.copyAll")}
          </Button>
        )}
      </div>
    );
  }
  return (
    <div className="-ms-1.5 flex flex-wrap items-center gap-1.5">
      {addresses.map((a, i) => (
        <AddressChip key={`${a.email}-${i}`} address={a} role={role} />
      ))}
      {addresses.length > 1 && (
        <button
          type="button"
          className="inline-flex items-center gap-1 rounded-control px-1.5 py-0.5 text-xs text-ink-faint transition-colors hover:bg-bg2 hover:text-ink"
          title={t("thread:details.copyAllHint")}
          onClick={(e) => {
            e.stopPropagation();
            const joined = addresses.map((a) => a.email).join(", ");
            void copyToClipboard(joined, t("thread:details.copiedAll", { count: addresses.length }));
          }}
        >
          <Icon name="copy" size={12} className="shrink-0" />
          {t("thread:details.copyAll")}
        </button>
      )}
    </div>
  );
}

/** `Name <email>` when a display name exists, bare email otherwise. */
function addressLine(a: { name: string | null; email: string }): string {
  return a.name && a.name.trim() ? `${a.name.trim()} <${a.email}>` : a.email;
}

/** Expanded header details (Gmail-style "show details"): full from/to/cc
 *  addresses as copyable chips, plus via, date and subject. Toggled from the
 *  recipient summary line. */
function MessageDetails({ message, viaDomain }: { message: MessageDetail; viaDomain: string | null }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  // Address rows render as copyable chips; text rows stay plain.
  const addressRows: Array<[string, Address[], "from" | "to"]> = [
    [t("thread:details.from"), [message.from], "from"],
    [t("thread:details.to"), message.to, "to"],
  ];
  if (message.cc.length > 0) addressRows.push([t("thread:details.cc"), message.cc, "to"]);
  const textRows: Array<[string, string]> = [];
  if (viaDomain) {
    // Full via identity when we have one (an email); just the domain otherwise.
    textRows.push([
      t("thread:details.via"),
      message.via && message.via !== viaDomain ? `${viaDomain} (${message.via})` : viaDomain,
    ]);
  }
  textRows.push([t("thread:details.date"), longTime(message.date)]);
  textRows.push([t("thread:details.subject"), message.subject || t("thread:noSubject")]);
  if (beta) {
    return (
      <div className={`co-fade-in ${s.details}`}>
        {addressRows.map(([label, addresses, role]) => (
          <div key={label} className="contents">
            <span className={`${s.detailLabel} ${s.detailLabelAddr}`}>
              <span className={s.detailLabelText}>{label}</span>
              {addresses.length > 2 && <span className={s.detailCount}>{addresses.length}</span>}
            </span>
            <AddressRow addresses={addresses} role={role} />
          </div>
        ))}
        {textRows.map(([label, value]) => (
          <div key={label} className="contents">
            <span className={`${s.detailLabel} ${s.detailLabelTop}`}>
              <span className={s.detailLabelText}>{label}</span>
            </span>
            <span className={s.detailValue}>{value}</span>
          </div>
        ))}
      </div>
    );
  }
  return (
    <div className="co-fade-in mx-5 mb-3 grid grid-cols-[max-content_1fr] items-center gap-x-3 gap-y-2.5 rounded-control border border-hairline bg-bg2/50 px-3.5 py-3 text-sm select-text">
      {addressRows.map(([label, addresses, role]) => (
        <div key={label} className="contents">
          <span className="self-start pt-1 text-right text-2xs font-semibold tracking-wide text-ink-faint uppercase">
            {label}
            {addresses.length > 2 && <span className="ml-1 font-normal tabular-nums">{addresses.length}</span>}
          </span>
          <AddressRow addresses={addresses} role={role} />
        </div>
      ))}
      {textRows.map(([label, value]) => (
        <div key={label} className="contents">
          <span className="self-start pt-0.5 text-right text-2xs font-semibold tracking-wide text-ink-faint uppercase">
            {label}
          </span>
          <span className="min-w-0 break-words text-ink">{value}</span>
        </div>
      ))}
    </div>
  );
}

/** Small paperclip marking a message that carries a real (non-inline) file. */
function PaperclipIcon({ className = "" }: { className?: string }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  return (
    <span
      className={beta ? s.clip : `shrink-0 text-ink-faint ${className}`}
      title={t("common:threadRow.hasAttachments")}
      aria-label={t("common:threadRow.attachment")}
    >
      <Icon name="paperclip" size={12} />
    </span>
  );
}

function MessageBody({ message }: { message: MessageDetail }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const [showQuoted, setShowQuoted] = useState(false);
  const [visible, quoted] = useMemo(
    () => splitQuotedTail(message.textBody ?? message.snippet),
    [message.textBody, message.snippet],
  );
  if (message.bodyState === "fetching" || (message.bodyState === "none" && !message.textBody)) {
    return <BodySkeleton snippet={message.snippet} />;
  }
  if (message.htmlBody) {
    return <HtmlBody html={message.htmlBody} messageId={message.id} />;
  }
  // (plaintext path below)
  if (beta) {
    return (
      <div>
        {visible && <pre className={s.plain}>{visible}</pre>}
        {quoted && (
          <div className={visible ? s.quoteGap : undefined}>
            {!showQuoted ? (
              <button
                type="button"
                className={s.dots}
                title={t("compose:showQuoted")}
                aria-label={t("compose:showQuoted")}
                onClick={() => setShowQuoted(true)}
              >
                <DotsIcon />
              </button>
            ) : (
              <div className={`co-fade-in ${s.quoteBlock}`}>
                <button type="button" className={s.textLink} onClick={() => setShowQuoted(false)}>
                  {t("compose:hideQuoted")}
                </button>
                <pre className={`${s.plain} ${s.plainQuoted}`}>{stripQuoteMarkers(quoted)}</pre>
              </div>
            )}
          </div>
        )}
      </div>
    );
  }
  return (
    <div>
      {visible && (
        <pre className="max-w-[90ch] font-sans text-md leading-[1.6] whitespace-pre-wrap text-ink">
          {visible}
        </pre>
      )}
      {quoted && (
        <div className={visible ? "mt-3" : ""}>
          {!showQuoted ? (
            <button
              className="inline-flex h-5 items-center rounded-control border border-hairline bg-bg2 px-2 text-ink-faint transition-colors hover:border-accent/40 hover:text-ink"
              title={t("compose:showQuoted")}
              aria-label={t("compose:showQuoted")}
              onClick={() => setShowQuoted(true)}
            >
              <DotsIcon />
            </button>
          ) : (
            <div className="co-fade-in border-l-2 border-hairline-strong pl-3">
              <button
                className="mb-1 text-xs text-ink-faint hover:text-ink"
                onClick={() => setShowQuoted(false)}
              >
                {t("compose:hideQuoted")}
              </button>
              <pre className="max-w-[90ch] font-sans text-base leading-[1.6] whitespace-pre-wrap text-ink-faint">
                {stripQuoteMarkers(quoted)}
              </pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** Placeholder shown while a body is being fetched: the snippet gives the
 *  reader something real immediately, shimmer lines hold the card's height
 *  so it doesn't jump open when the body lands. */
function BodySkeleton({ snippet }: { snippet?: string | null }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  if (beta) {
    return (
      <div aria-busy="true">
        {snippet && <p className={s.snippet}>{snippet}</p>}
        <Skeleton lines={5} label={t("thread:loadingMessage")} />
      </div>
    );
  }
  return (
    <div aria-busy="true">
      {snippet && (
        <p className="mb-3 max-w-[90ch] text-md leading-[1.6] text-ink-faint">{snippet}</p>
      )}
      <div className="flex flex-col gap-2.5">
        {[94, 100, 86, 68, 42].map((w, i) => (
          <div key={i} className="co-skeleton h-3.5 rounded" style={{ width: `${w}%` }} />
        ))}
      </div>
    </div>
  );
}

/** Render an email on a light page inside the dark theme: its own colors,
 *  untouched, on white with a little padding so the page reads as a sheet. */
function showOnLightPage(doc: Document) {
  const root = doc.documentElement;
  root.dataset.lightPage = "";
  root.style.colorScheme = "light";
  root.style.setProperty("--comail-text", "#202124");
  root.style.setProperty("--comail-muted", "#5f6368");
  const body = doc.body;
  body.style.background = "#fff";
  body.style.padding = "16px";
  body.style.borderRadius = "10px";
}

function syncEmailTextColors(root: HTMLElement, style: CSSStyleDeclaration) {
  // A light page keeps its own dark ink (showOnLightPage).
  if (root.dataset.lightPage !== undefined) return;
  root.style.setProperty("--comail-text", style.getPropertyValue("--text").trim());
  root.style.setProperty("--comail-muted", style.getPropertyValue("--text-muted").trim());
}

/** Outlook zeroes paragraph margins in a stylesheet the sanitizer drops, and
 *  spaces lines with empty paragraphs instead: without this rule every line
 *  gets a blank line's margin (#222). Older stored mail has no marker, but
 *  Outlook's inline mso- properties give it away. */
const OUTLOOK_PARAGRAPH_CSS = "  p { margin: 0; }";
function outlookParagraphs(html: string): boolean {
  return html.includes("data-comail-outlook") || /\bmso-[a-z-]+\s*:/i.test(html);
}

/** Sanitized HTML rendered inside a sandboxed iframe with theme-matched CSS.
 *  The trailing quoted/forwarded reply is collapsed behind a "⋯" toggle so a
 *  message shows just its new content, matching the plaintext path. */
function HtmlBody({ html: fullHtml, messageId }: { html: string; messageId: number }) {
  const { t } = useTranslation();
  const beta = useBetaUi();
  const [showQuoted, setShowQuoted] = useState(false);
  const [visibleHtml, quotedHtml] = useMemo(() => splitQuotedHtml(fullHtml), [fullHtml]);
  const html = showQuoted || !quotedHtml ? fullHtml : visibleHtml;
  // null = not measured yet; the skeleton keeps the space until then.
  const [height, setHeight] = useState<number | null>(null);
  // The link under the pointer, shown like a browser's status bar so a link
  // can be checked before it's clicked (#186).
  const [hoverHref, setHoverHref] = useState<string | null>(null);
  const iframeRef = useRef<HTMLIFrameElement>(null);
  const observerRef = useRef<ResizeObserver | null>(null);
  // Current zoom applied to fit wide content; kept in a ref so measure() can
  // recover the natural width and converge without oscillating.
  const zoomRef = useRef(1);
  const { data: settings } = useSettings();
  const settingLoadImages = settings?.loadRemoteImages === true;
  // Per-message override for the "Load images" bar (independent of the setting).
  const [loadImagesOverride, setLoadImagesOverride] = useState(false);
  const loadRemoteImages = settingLoadImages || loadImagesOverride;
  // Emails whose layout leans on remote images collapse when those are blocked,
  // so offer to load them (only when the body actually references http(s) media).
  const hasRemoteImages = useMemo(
    () =>
      /<img\b[^>]*\bsrc\s*=\s*["']?\s*https?:/i.test(fullHtml) ||
      /background(?:-image)?\s*[:=][^;"']*url\(\s*["']?\s*https?:/i.test(fullHtml),
    [fullHtml],
  );

  const theme = useUi((s) => s.theme);
  const srcDoc = useMemo(() => {
    const root = getComputedStyle(document.documentElement);
    const text = root.getPropertyValue("--text").trim() || "#222";
    const muted = root.getPropertyValue("--text-muted").trim() || "#666";
    const accent = root.getPropertyValue("--accent").trim() || "#714cb6";
    const scheme = root.getPropertyValue("--iframe-scheme").trim() || "light";
    // On dark themes the email is blended in after load (adaptDocumentForDarkMode
    // in onLoad), once getComputedStyle can resolve its <style>/class colors.
    // Trailing blank spacers are dropped so a short reply isn't rendered into a
    // tall iframe of empty space.
    // Viewport units are pinned to the reading area: inside the frame they
    // would track the frame's own height, which follows the content.
    const body = pinViewportUnits(trimTrailingEmptyHtml(html), {
      width: window.innerWidth,
      height: window.innerHeight,
    });
    // CSP inside the sandboxed iframe: remote http(s) images only when the
    // "load remote images" setting is on; inline/data images always allowed.
    // The app itself runs in a secure context, so plain http: images (still
    // common in marketing mail, e.g. TikTok's logo CDN) are blocked by the
    // webview as mixed content no matter what img-src allows. upgrade-
    // insecure-requests rewrites them to https: before the fetch, which the
    // hosts serving them invariably support.
    const imgSrc = loadRemoteImages ? "data: cid: http: https:" : "data: cid:";
    const upgrade = loadRemoteImages ? "; upgrade-insecure-requests" : "";
    // no-referrer: remote images and CSS backgrounds (when loading is on)
    // don't tell the sender's servers which app or page fetched them.
    return `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src ${imgSrc}${upgrade}">
<meta name="referrer" content="no-referrer">
<base target="_top">
<style>
  :root { color-scheme: ${scheme}; }
  /* height:auto defeats emails whose layout is sized to height:100% - against
     the iframe's short default height those collapse and scrollHeight can't
     measure the real content, leaving the body clipped with an inner scrollbar. */
  html, body { margin: 0; padding: 0; background: transparent; height: auto !important; min-height: 0 !important; }
  /* The frame is sized to the whole email, so it never scrolls vertically;
     this keeps a scrollbar from flashing while the height catches up (a late
     image, the resize transition) or from a sub-pixel rounding. Wide content
     still scrolls sideways (overflow-x stays auto). */
  html { overflow-y: hidden !important; }
  body {
    /* Absolutely positioned blocks resolve against the email, not the frame's
       viewport, so one placed at bottom/top:100% can't grow the frame forever. */
    position: relative;
    font: 15px/1.6 ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
    color: var(--comail-text, ${text}); overflow-wrap: break-word;
    /* The app sets a global user-select:none; make email text explicitly
       selectable so the user can copy content (e.g. an OTP) out of it. */
    -webkit-user-select: text; user-select: text;
    /* Contain child margins in a block-formatting context. Otherwise a leading/
       trailing <p> margin collapses through the margin-less body and escapes
       body.scrollHeight, so the frame is measured a margin short and clips the
       content behind an inner scrollbar. flow-root folds those margins back in. */
    display: flow-root;
  }
  /* Theme-consistent defaults for otherwise-unstyled emails. All accents are
     derived from the app's own text/accent via color-mix so they track both
     light and dark; every rule is low-specificity so an email's own CSS wins. */
  a { color: ${accent}; text-underline-offset: 2px;
    text-decoration-color: color-mix(in srgb, ${accent} 40%, transparent); }
  a:hover { text-decoration-line: underline; }
  ::selection { background: color-mix(in srgb, ${accent} 24%, transparent); }
  h1, h2, h3, h4, h5, h6 { color: var(--comail-text, ${text}); line-height: 1.3; }
  /* max-width caps an overflowing image; height:auto keeps its aspect ratio
     when that cap shrinks the width. Scope height:auto to imgs that declare a
     width - an unconditional rule overrides a height-only signature logo's
     height="65" attribute, dropping its sizing so it balloons to the image's
     natural width. */
  img { max-width: 100%; }
  img[width] { height: auto; }
  hr { border: 0; height: 1px; background: color-mix(in srgb, ${text} 14%, transparent); margin: 1.25em 0; }
  code, kbd, samp { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 0.9em; background: color-mix(in srgb, ${text} 6%, transparent);
    padding: 0.12em 0.35em; border-radius: 5px; }
  pre { white-space: pre-wrap; font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    background: color-mix(in srgb, ${text} 4%, transparent); padding: 12px 14px;
    border-radius: 8px; overflow-x: auto; }
  pre code { background: none; padding: 0; font-size: inherit; }
  blockquote { border-left: 3px solid color-mix(in srgb, ${accent} 45%, transparent);
    margin: 0.8em 0; padding: 2px 0 2px 14px; color: var(--comail-muted, ${muted}); }
  table { max-width: 100%; }
${outlookParagraphs(fullHtml) ? OUTLOOK_PARAGRAPH_CSS : ""}
</style></head><body>${body}</body></html>`;
  }, [html, fullHtml, loadRemoteImages, theme]);

  useEffect(() => {
    const root = iframeRef.current?.contentDocument?.documentElement;
    if (root) syncEmailTextColors(root, getComputedStyle(document.documentElement));
  }, [settings?.higherDarkContrast]);

  // Wide emails (fixed-width layout tables, long unbreakable tokens) overflow
  // the card and would otherwise show a horizontal scrollbar. Zoom the whole
  // document down so it fits the available width instead - unlike a CSS
  // transform, `zoom` reflows the layout, so the content actually shrinks and
  // no scrollbar appears.
  //
  // Computed ONCE per load from the *unzoomed* natural width, deliberately NOT
  // from the ResizeObserver: applying zoom rewraps text (e.g. a long instanceId
  // token), which changes the natural width, which changes the zoom - a loop
  // that never converges and spins the CPU until the tab hangs. Measuring the
  // true width once (zoom cleared first) also avoids the stale `scrollWidth/cur`
  // estimate that could over-shrink an email that already fit.
  const fitWidth = () => {
    const iframe = iframeRef.current;
    const body = iframe?.contentDocument?.body;
    if (!iframe || !body) return;
    body.style.removeProperty("zoom");
    const avail = iframe.clientWidth;
    const natural = body.scrollWidth;
    // Fit wide content, but never below 55%: past that a single wide element
    // (e.g. an injected "external sender" banner) would shrink the whole email
    // into an unreadable strip. Beyond the floor we let it scroll instead.
    // Require a real overflow margin so tiny differences don't zoom.
    const zoom = avail > 200 && natural > avail + 4 ? Math.max(0.55, avail / natural) : 1;
    if (zoom < 1) body.style.setProperty("zoom", String(zoom));
    zoomRef.current = zoom;
  };

  // Height only - safe to run repeatedly from the ResizeObserver because it
  // never touches zoom or width, so it can't feed back into a reflow loop.
  // The forced `html,body { height:auto !important }` above makes the root's
  // laid-out box the true content height, so it both grows and shrinks; its
  // bounding rect is in the frame's own pixels, so it already reflects any
  // applied zoom. documentElement.scrollHeight never reports less than the
  // frame's own height, so folding it in unconditionally would ratchet the
  // frame up (a dead gap below an email after its quote collapses); it only
  // counts while content actually spills past the frame (positioned or
  // oversized blocks outside the body's box). No fixed ceiling: a long email
  // gets a frame as tall as it is, rather than an inner scrollbar.
  const measure = () => {
    const doc = iframeRef.current?.contentDocument;
    const root = doc?.documentElement;
    const body = doc?.body;
    if (!root || !body) return;
    const content = Math.max(root.getBoundingClientRect().height, body.getBoundingClientRect().height);
    const overflow = root.scrollHeight > root.clientHeight + 1 ? root.scrollHeight : null;
    // A horizontal scrollbar (wide email, classic scrollbars) takes height.
    const hScrollbar = Math.max(0, (doc.defaultView?.innerHeight ?? 0) - root.clientHeight);
    const next = emailFrameHeight({ content, overflow, hScrollbar });
    if (next > FRAME_MAX_PX) {
      // Something keeps growing with the frame: stop chasing it, let it scroll.
      root.style.setProperty("overflow-y", "auto", "important");
      setHeight(FRAME_MAX_PX);
      return;
    }
    setHeight(next);
  };

  const onLoad = () => {
    const doc = iframeRef.current?.contentDocument;
    if (!doc?.body) return;
    // Fresh document (srcDoc/theme change) starts unzoomed.
    zoomRef.current = 1;
    // Blend the email into the dark theme now that its CSS has resolved. On the
    // light theme instead, rescue near-white text whose dark background was lost
    // when the sanitizer stripped its <style>/class rule (it would render
    // invisibly on our light card).
    const rootStyle = getComputedStyle(document.documentElement);
    syncEmailTextColors(doc.documentElement, rootStyle);
    const scheme = rootStyle.getPropertyValue("--iframe-scheme").trim();
    if (scheme === "dark" && prefersLightPage(doc.body)) {
      // Light-only or not safely recolorable (#192): show it as designed, on
      // a light page, instead of half-adapting it into unreadable text.
      showOnLightPage(doc);
    } else if (scheme === "dark") {
      adaptDocumentForDarkMode(doc.body);
      const canvas =
        rootStyle.getPropertyValue("--surface").trim() || rootStyle.getPropertyValue("--bg1").trim() || "#18181b";
      fixUnreadableOnDark(doc.body, canvas, rootStyle.getPropertyValue("--text").trim() || "#e5e5e5");
    } else {
      fixInvisibleText(doc.body, rootStyle.getPropertyValue("--text").trim() || "#222");
    }
    // Fit width once (may apply a zoom), then measure the resulting height.
    fitWidth();
    measure();
    repaint();
    if (import.meta.env.DEV) {
      performance.mark(`message-painted:${messageId}`);
    }
    // Keep the height in sync as images/fonts finish loading inside the
    // sandboxed doc (no scripts allowed there, so observe from out here).
    // The observer runs `measure` (height only) - never `fitWidth` - so a late
    // reflow can't restart the zoom feedback loop.
    observerRef.current?.disconnect();
    observerRef.current = new ResizeObserver(measure);
    observerRef.current.observe(doc.body);
    observerRef.current.observe(doc.documentElement);
    // Images that finish (or fail, swapping in a broken-image box) and fonts.
    doc.addEventListener("load", measure, true);
    doc.addEventListener("error", measure, true);
    void doc.fonts?.ready.then(measure).catch(() => {});
    // Clicking inside the email moves keyboard focus into this sandboxed
    // iframe. WKWebView (what the app ships on) then delivers keydowns to NO
    // listener at all - not this document, not the parent window - so every
    // app shortcut (Esc, Cmd+K palette, J/K, R…) dies. The parent-blur focus
    // guard misses same-page focus moves in WKWebView, but mouse events DO
    // fire in here, and a click is the only way focus gets in - so reclaim
    // focus for the parent right after each click / completed selection.
    doc.addEventListener("mouseup", reclaimIframeFocus);
    // Mouse back/forward over the body fire in here, not on the parent window.
    installFrameMouseNav(doc);
    // In Blink, keydowns do fire on this document while it briefly holds
    // focus, so also route them through the registry directly. It applies its own guards (typing in a field or
    // activating a focused link is left native), so we forward every key -
    // except the native clipboard/selection shortcuts, which must stay native
    // so the user can select and copy text (e.g. an OTP code) out of the email.
    doc.addEventListener("keydown", (e) => {
      const mod = e.metaKey || e.ctrlKey;
      const key = e.key.toLowerCase();
      // Cmd/Ctrl+C: the Edit-menu Copy works, but WKWebView won't run the
      // default copy for a selection inside this sandboxed subframe on the bare
      // keystroke, so it silently does nothing. navigator.clipboard can't help
      // here either: with focus inside the subframe WebKit rejects the parent
      // document's async clipboard write as "not focused". execCommand("copy")
      // on the iframe's own document is the path that works - it runs
      // synchronously in the document that holds both the focus and the
      // selection, and the keydown counts as its user gesture.
      if (mod && key === "c") {
        const text = doc.getSelection()?.toString();
        if (text) {
          e.preventDefault();
          if (!doc.execCommand("copy")) {
            // Last resort if the legacy command is ever disabled.
            void navigator.clipboard.writeText(text).catch(() => {});
          }
        }
        return;
      }
      // Leave the remaining native selection/clipboard shortcuts alone; routing
      // Cmd/Ctrl+A through the registry would fire the app's "select all".
      if (mod && (key === "a" || key === "x" || key === "v")) return;
      dispatchKeyboardEvent(e);
    });
    // The sandboxed iframe runs no scripts, so links can't reach a browser on
    // their own. Intercept clicks from out here and hand http(s)/mailto links to
    // the OS (default browser / mail client). If this ever misses, the link's
    // target="_top" escalates to a top navigation caught by the Rust
    // on_navigation backstop.
    const linkAt = (target: EventTarget | null) =>
      (target as Element | null)?.closest?.("a[href],area[href]") as HTMLAnchorElement | HTMLAreaElement | null;
    doc.addEventListener("mouseover", (e) => {
      const href = linkAt(e.target)?.href;
      setHoverHref(href && /^(https?|mailto):/i.test(href) ? href : null);
    });
    doc.addEventListener("mouseout", (e) => {
      if (!linkAt(e.relatedTarget)) setHoverHref(null);
    });
    doc.addEventListener(
      "click",
      (e) => {
        const anchor = (e.target as Element | null)?.closest?.("a[href],area[href]") as
          | HTMLAnchorElement
          | HTMLAreaElement
          | null;
        if (!anchor) return;
        // No link in an email navigates this window: data:, relative and
        // other schemes would replace the app with the sender's page.
        e.preventDefault();
        const href = anchor.href;
        if (/^(https?|mailto):/i.test(href)) {
          void openUrl(href).catch(() => {});
        }
      },
      true,
    );
  };

  useEffect(() => () => observerRef.current?.disconnect(), []);

  // macOS WKWebView discards the sandboxed iframe's rasterized backing store
  // while the app is hidden (Cmd+H) or fully occluded; on reactivation the
  // frame stays blank until something invalidates it (selecting text repaints
  // only the region it touches - hence the blank band above a selection). Force
  // the whole subframe to re-rasterize when the window becomes visible/focused:
  // compositing its <body> as a translucent layer for one frame (opacity != 1)
  // repaints the entire document, then we restore it. The change must span
  // frames - a same-frame round-trip (e.g. display none→block) is coalesced by
  // WebKit to the same computed value and never repaints the stale surface.
  //
  // The same stale surface bites on first open: a freshly loaded subframe that
  // was hidden while being measured can come up blank until clicked, so this
  // also runs once the frame is revealed and after every (re)load.
  const rafRef = useRef<[number, number]>([0, 0]);
  const repaint = () => {
    if (document.visibilityState === "hidden") return;
    const body = iframeRef.current?.contentDocument?.body;
    if (!body) return;
    body.style.opacity = "0.9999";
    // Two frames guarantee the translucent state is actually painted before
    // we revert, so the full re-raster can't be optimized away.
    cancelAnimationFrame(rafRef.current[0]);
    cancelAnimationFrame(rafRef.current[1]);
    rafRef.current[0] = requestAnimationFrame(() => {
      rafRef.current[1] = requestAnimationFrame(() => {
        const b = iframeRef.current?.contentDocument?.body;
        if (b) b.style.opacity = "";
        measure();
      });
    });
  };

  const measured = height !== null;
  useEffect(() => {
    if (measured) repaint();
  }, [measured]);

  useEffect(() => {
    document.addEventListener("visibilitychange", repaint);
    window.addEventListener("focus", repaint);
    // The DOM focus/visibility events don't always fire in a Tauri webview on
    // macOS app hide/unhide, so also listen to the native window focus event.
    let unlisten: (() => void) | undefined;
    let disposed = false;
    if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
      import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) =>
          getCurrentWindow().onFocusChanged(({ payload: focused }) => {
            if (focused) repaint();
          }),
        )
        .then((un) => {
          if (disposed) un();
          else unlisten = un;
        })
        .catch(() => {
          /* native focus tracking is a nicety, never fatal */
        });
    }
    return () => {
      disposed = true;
      unlisten?.();
      cancelAnimationFrame(rafRef.current[0]);
      cancelAnimationFrame(rafRef.current[1]);
      document.removeEventListener("visibilitychange", repaint);
      window.removeEventListener("focus", repaint);
    };
  }, []);

  return (
    <div className="relative" onMouseLeave={() => setHoverHref(null)}>
      {hoverHref &&
        createPortal(
          <div className={s.linkStatus} role="status">
            {hoverHref.replace(/^mailto:/i, "")}
          </div>,
          document.body,
        )}
      {hasRemoteImages && !loadRemoteImages && beta && (
        <div className={s.remote}>
          <span className={s.remoteText}>{t("thread:remoteImages.hidden")}</span>
          <Button size="sm" variant="secondary" onClick={() => setLoadImagesOverride(true)}>
            {t("thread:remoteImages.load")}
          </Button>
        </div>
      )}
      {hasRemoteImages && !loadRemoteImages && !beta && (
        <div className="mb-2 flex items-center gap-3 rounded-control border border-hairline bg-bg2 px-3 py-1.5 text-sm text-ink-muted">
          <span className="min-w-0 flex-1 truncate">{t("thread:remoteImages.hidden")}</span>
          <button
            type="button"
            className="shrink-0 rounded border border-hairline px-2 py-0.5 font-medium text-accent hover:!border-accent/50"
            onClick={() => setLoadImagesOverride(true)}
          >
            {t("thread:remoteImages.load")}
          </button>
        </div>
      )}
      {!measured && <BodySkeleton />}
      <iframe
        ref={iframeRef}
        data-app-iframe
        // allow-top-navigation-by-user-activation lets a clicked link (base
        // target="_top") escalate to a top-level navigation, which the Rust
        // on_navigation backstop intercepts and opens in the OS browser if the
        // JS click handler below didn't already.
        sandbox="allow-same-origin allow-top-navigation-by-user-activation"
        referrerPolicy="no-referrer"
        srcDoc={srcDoc}
        onLoad={onLoad}
        // Re-check once the height transition settles: content spilling
        // outside the body's box doesn't resize it, so nothing else would.
        onTransitionEnd={measure}
        // Hidden with opacity (not visibility) while unmeasured: WebKit skips
        // rasterizing a visibility:hidden subframe and doesn't repaint it when
        // it's revealed, so the body showed blank until clicked. No fade-in
        // for the same reason - animating a just-revealed subframe's opacity
        // leaves the same stale, empty layer.
        className={`w-full border-0 ${measured ? "" : "pointer-events-none absolute inset-x-0 top-0 opacity-0"}`}
        style={{ height: height ?? "100%", transition: "height 140ms ease-out" }}
        title={t("thread:messageBodyTitle")}
      />
      {quotedHtml &&
        beta &&
        (!showQuoted ? (
          <button
            type="button"
            className={`${s.dots} ${s.dotsAfter}`}
            title={t("compose:showQuoted")}
            aria-label={t("compose:showQuoted")}
            onClick={() => setShowQuoted(true)}
          >
            <DotsIcon />
          </button>
        ) : (
          <button type="button" className={`${s.textLink} ${s.textLinkAfter}`} onClick={() => setShowQuoted(false)}>
            {t("compose:hideQuoted")}
          </button>
        ))}
      {quotedHtml &&
        !beta &&
        (!showQuoted ? (
          <button
            className="mt-1 inline-flex h-5 items-center rounded-control border border-hairline bg-bg2 px-2 text-ink-faint transition-colors hover:border-accent/40 hover:text-ink"
            title={t("compose:showQuoted")}
            aria-label={t("compose:showQuoted")}
            onClick={() => setShowQuoted(true)}
          >
            <DotsIcon />
          </button>
        ) : (
          <button
            className="mt-1 text-xs text-ink-faint hover:text-ink"
            onClick={() => setShowQuoted(false)}
          >
            {t("compose:hideQuoted")}
          </button>
        ))}
    </div>
  );
}
