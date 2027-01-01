import { displaySubject } from "../../lib/subject";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { prepareComposeSource } from "../../lib/composeSource";
import { calendarPrefill } from "../../lib/calendarSuggestion";
import { call } from "../../ipc/commands";
import { errorMessage } from "../../ipc/errors";
import type { MessageDetail } from "../../ipc/types";
import { deleteDrafts, performThreadAction } from "../../queries/actions";
import { queryClient } from "../../queries/client";
import { useSettings, useThread } from "../../queries/hooks";
import { useBetaUi, useKitReader } from "../../lib/betaUi";
import { useAskingInPanes, useReadingPane } from "../../lib/layout";
import { savedComposer, useUi } from "../../stores/ui";

import { relativeTime } from "../../lib/format";
import { getCommands, runAvailableCommand, useShortcutHint, withShortcut } from "../../keyboard/registry";
import { latestUnsubscribeMessage, unsubscribeFromMessage } from "../../lib/unsubscribe";
import { Composer } from "../compose/Composer";
import { AiBadge, AiSurface } from "../ui/Ai";
import { Button, IconButton } from "../ui/Button";
import { SectionLabel } from "../ui/Field";
import { Spinner } from "../ui/Spinner";
import { Icon, type IconName } from "../ui/Icon";
import { Badge } from "../kit/badge/badge";
import { Kbd } from "../kit/kbd/kbd";
import { FIND_EVENT, FindInConversation } from "./FindInConversation";
import { MessageCard } from "./MessageCard";
import st from "./thread.module.css";
import { dateLocale } from "../../lib/dateLocale";
import { isSetAside } from "../../lib/aside";

/** Any of these means the user took over scrolling, ending the on-open
 *  auto-align (wheel/trackpad, touch, keyboard nav, scrollbar drag). */
const USER_SCROLL_EVENTS = ["wheel", "touchstart", "keydown", "mousedown"] as const;
/** On open, keep the anchor message in place until no message has resized for
 *  this long, or at most SETTLE_MAX_MS. */
const SETTLE_QUIET_MS = 5000;
const SETTLE_MAX_MS = 15000;
/** Space above a message aligned to the top of the reader. */
const ALIGN_TOP_GAP = 16;

/** Open a saved draft in the composer. A reply opens inside its
 *  conversation, under the email it answers: pass the thread's `messages`, or
 *  its `threadId` when they aren't loaded (the assistant's "Open draft"). */
export function openConversationDraft({
  draftId, copy, messages, threadId,
}: { draftId: number; copy: boolean; messages: readonly MessageDetail[]; threadId?: number | null }) {
  useUi.getState().openComposer(async () => {
    try {
      const draft = await call(copy ? "get_draft" : "reopen_draft", { draftId });
      let pool = messages;
      if (draft.inReplyToMessageId != null && !pool.some((m) => m.id === draft.inReplyToMessageId) && threadId != null) {
        pool = (await call("get_thread", { threadId })).messages;
      }
      const replyTo = pool.find((message) => message.id === draft.inReplyToMessageId);
      return savedComposer(draft, replyTo, copy);
    } catch (err) {
      useUi.getState().pushToast({
        kind: "error",
        message: i18n.t("thread:draftOpenFailed", { detail: errorMessage(err) }),
      });
    }
  });
}

export function ConversationScreen({ threadId }: { threadId: number }) {
  const { t } = useTranslation();
  const hint = useShortcutHint();
  const { data, isLoading, isError } = useThread(threadId);
  const focusedMessageId = useUi((s) => s.focusedMessageId);
  const visibleThreadIds = useUi((s) => s.visibleThreadIds);
  const openThread = useUi((s) => s.openThread);
  const openComposer = useUi((s) => s.openComposer);
  const set = useUi((s) => s.set);
  const hasSummary = useUi((s) => s.aiSummaries[threadId] != null);
  // Settings > Reading > Expand all messages.
  const expandAll = useSettings().data?.expandAllMessages ?? false;
  // BETA: the reply target is picked by clicking a message, not by hovering.
  // Hover re-targeted whatever the pointer crossed on its way to the command
  // bar's Reply button, so the reply went to the wrong message.
  const beta = useBetaUi();
  // The kit look, or the classic thread style (classic layout, or Focus with
  // Settings > Focus layout > Thread style set to classic).
  const kit = useKitReader();
  // An email opened from an Ask AI answer covers the chat, so it needs a way back.
  const asking = useAskingInPanes();
  const panes = useReadingPane() && !beta && !asking;
  // Pointer selection (hover / click) makes a message the reply target without
  // scrolling the view - only keyboard nav (N/P) scrolls the cursor into view.
  const selectMessage = (id: number) => {
    if (useUi.getState().focusedMessageId !== id)
      set({ focusedMessageId: id, messageCursorSource: "pointer" });
  };
  const composer = useUi((s) => s.composer);
  const inlineComposer = composer != null && composer.replyTo?.threadId === threadId;

  // Explicit expand/collapse overrides (id -> expanded)
  const [overrides, setOverrides] = useState<Record<number, boolean>>({});
  useEffect(() => setOverrides({}), [threadId]);

  // Keyboard message nav (N/P) expands the message it lands on and keeps it
  // open. Pointer selection (hover/click) never triggers this, so moving the
  // mouse to pick a reply target doesn't expand or collapse anything.
  useEffect(() => {
    if (focusedMessageId != null && useUi.getState().messageCursorSource === "keyboard") {
      setOverrides((o) => ({ ...o, [focusedMessageId]: true }));
    }
  }, [focusedMessageId]);

  // Ref on the newest (last) message so the count header can jump to it on long
  // threads. We walk up from it to find the actual scroll container (the
  // overflow-y-auto wrapper isn't reliably the scroller at runtime) and scroll
  // that fully to the bottom - guaranteed to land on the latest message.
  const lastMsgRef = useRef<HTMLDivElement>(null);
  const scrollToLatest = () => {
    const target = lastMsgRef.current;
    if (!target) return;
    // Belt-and-suspenders, because the real scroll container differs between
    // the Tauri webview and the browser, and native `behavior:"smooth"` is
    // unreliable there:
    //   1. scrollIntoView lets the engine find and scroll the right container.
    //   2. Then force every overflowing ancestor + the document to the bottom
    //      (instant assignment; harmless no-op on non-scrollers).
    target.scrollIntoView({ block: "end" });
    for (let el: HTMLElement | null = target.parentElement; el; el = el.parentElement) {
      if (el.scrollHeight > el.clientHeight + 1) el.scrollTop = el.scrollHeight;
    }
    const doc = document.scrollingElement as HTMLElement | null;
    if (doc) doc.scrollTop = doc.scrollHeight;
  };

  // On open, bring the message that matters (first unread, else the latest)
  // to the middle of the view. Without this, long threads open pinned to the
  // top and the new mail sits below the fold. Runs once per thread; keyboard
  // and pointer scrolling afterwards are untouched.
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const autoScrolledFor = useRef<number | null>(null);
  // Whether the on-open anchor is the very first message (nothing read above
  // it). Set in render below; read by the auto-center effect.
  const anchorIsFirstRef = useRef(false);
  // The anchor chosen when this thread opened (see below).
  const anchorFor = useRef<{ threadId: number; id: number | undefined } | null>(null);
  // Messages that were unread when the thread opened. They stay expanded:
  // opening marks the thread read about half a second later, and following
  // the live read state then folded all but the newest back up (#183).
  const unreadOnOpen = useRef<{ threadId: number; ids: Set<number> } | null>(null);

  // A freshly opened thread must start at the top. App keeps a single
  // ConversationScreen mounted (no key), so the scroll container is reused and
  // its scrollTop otherwise carries over from the previous email - most visible
  // at small window sizes, where the thread actually overflows. Reset it as a
  // layout effect so the top lands before the browser paints the new thread,
  // once per thread (never on later `data` changes like auto-mark-read, which
  // would yank a reader back to the top). The real scroller differs between the
  // Tauri webview and the browser, so clear the wrapper, any overflowing
  // ancestor, and the document - the reverse of scrollToLatest.
  const scrollerRef = useRef<HTMLDivElement>(null);
  // ⌘F: find in this conversation. The count refocuses an open bar.
  const [findSignal, setFindSignal] = useState(0);
  useEffect(() => {
    const onFind = () => setFindSignal((n) => n + 1);
    window.addEventListener(FIND_EVENT, onFind);
    return () => window.removeEventListener(FIND_EVENT, onFind);
  }, []);
  useEffect(() => setFindSignal(0), [threadId]);
  const scrollResetFor = useRef<number | null>(null);
  useLayoutEffect(() => {
    if (!data || scrollResetFor.current === threadId) return;
    const el = scrollerRef.current;
    if (!el) return;
    scrollResetFor.current = threadId;
    el.scrollTop = 0;
    for (let a: HTMLElement | null = el.parentElement; a; a = a.parentElement)
      if (a.scrollHeight > a.clientHeight + 1) a.scrollTop = 0;
    const doc = document.scrollingElement as HTMLElement | null;
    if (doc) doc.scrollTop = 0;
  }, [data, threadId]);

  useEffect(() => {
    if (!data || autoScrolledFor.current === threadId) return;
    autoScrolledFor.current = threadId;
    // The first unread IS the first message: the layout effect already parked us
    // at the top, which is where new mail should start. Only threads with read
    // history above the new mail need centering to pull it above the fold.
    if (anchorIsFirstRef.current) return;

    // A message that (nearly) fills the viewport aligns to its top so its body
    // occupies the screen; a short one centers so the surrounding thread stays
    // visible for context.
    // Scrolls the reader's own scroller by arithmetic rather than
    // scrollIntoView, which also nudges every scrollable ancestor.
    const align = () => {
      const el = anchorRef.current;
      const scroller = scrollerRef.current;
      if (!el || !scroller) return;
      const viewH = scroller.clientHeight;
      const offset = el.getBoundingClientRect().top - scroller.getBoundingClientRect().top;
      const gap = el.offsetHeight > viewH * 0.6 ? ALIGN_TOP_GAP : Math.max(ALIGN_TOP_GAP, (viewH - el.offsetHeight) / 2);
      const top = Math.max(0, Math.min(scroller.scrollTop + offset - gap, scroller.scrollHeight - viewH));
      if (Math.abs(top - scroller.scrollTop) > 1) scroller.scrollTop = top;
    };

    // Message bodies render into sandboxed iframes that are measured and grow
    // well after first paint (body fetch, remote images, the height
    // transition), so a one-shot scroll lands short: at scroll time the anchor
    // is a small skeleton at the very end of the content, the scroller clamps
    // at its bottom, and once the iframe grows the message header is left
    // pinned at the bottom edge with the whole body below the fold. Instead,
    // re-align on every content resize until the layout settles - and stop
    // the moment the user scrolls on their own. With every message expanded,
    // the bodies above the anchor load one by one (and shrink when a wide
    // one is zoomed to fit), and WebKit has no scroll anchoring to hold the
    // place meanwhile, so "settled" means no resize for a while, not a fixed
    // two seconds.
    let done = false;
    let quiet = 0;
    const onResize = () => {
      align();
      window.clearTimeout(quiet);
      quiet = window.setTimeout(stop, SETTLE_QUIET_MS);
    };
    const ro = new ResizeObserver(onResize);
    const stop = () => {
      if (done) return;
      done = true;
      ro.disconnect();
      for (const ev of USER_SCROLL_EVENTS) window.removeEventListener(ev, stop, true);
      window.clearTimeout(settle);
      window.clearTimeout(quiet);
    };
    const content = scrollerRef.current?.firstElementChild;
    if (content) ro.observe(content);
    for (const ev of USER_SCROLL_EVENTS) window.addEventListener(ev, stop, true);
    const settle = window.setTimeout(stop, SETTLE_MAX_MS);
    const raf = requestAnimationFrame(align);
    return () => {
      cancelAnimationFrame(raf);
      stop();
    };
  }, [data, threadId]);

  // Hide the draft that's open in the inline composer so it isn't double-rendered.
  const editingDraftId = useUi((s) => s.editingDraftId);
  const hiddenDraftId = inlineComposer ? editingDraftId : null;
  const messages = useMemo(
    () => (data?.messages ?? []).filter((m) => m.id !== hiddenDraftId),
    [data, hiddenDraftId],
  );

  // ";" (toggle-expand-all): expand every message, or, when all are already
  // open, fold back to the usual view (unread + latest, or all with the
  // Expand-all setting on).
  const messageIdsRef = useRef<{ id: number; isRead: boolean }[]>([]);
  messageIdsRef.current = messages.map((m) => ({ id: m.id, isRead: m.isRead }));
  const isExpandedRef = useRef<(id: number, isRead: boolean) => boolean>(() => false);
  useEffect(() => {
    const onToggle = () => {
      const msgs = messageIdsRef.current;
      const allOpen = msgs.every((m) => isExpandedRef.current(m.id, m.isRead));
      if (allOpen) setOverrides(expandAll ? Object.fromEntries(msgs.map((m) => [m.id, m.id === msgs[msgs.length - 1]?.id])) : {});
      else setOverrides(Object.fromEntries(msgs.map((m) => [m.id, true])));
    };
    window.addEventListener("comail:toggle-expand-all", onToggle);
    return () => window.removeEventListener("comail:toggle-expand-all", onToggle);
  }, [expandAll]);

  // Up / down scroll the email from the keyboard, wherever focus is (#241).
  // A step about three lines long; a held key repeats it. What actually
  // scrolls differs between layouts and webviews (the wrapper or one of its
  // ancestors), so move whichever has the most to scroll.
  useEffect(() => {
    const onScroll = (e: Event) => {
      const dir = (e as CustomEvent<number>).detail;
      let target: HTMLElement | null = null;
      let range = 1;
      for (let el: HTMLElement | null = scrollerRef.current; el; el = el.parentElement) {
        const r = el.scrollHeight - el.clientHeight;
        if (r > range && /auto|scroll/.test(getComputedStyle(el).overflowY)) {
          target = el;
          range = r;
        }
      }
      (target ?? (document.scrollingElement as HTMLElement | null))?.scrollBy({ top: dir * 64, behavior: "instant" });
    };
    window.addEventListener("comail:scroll", onScroll);
    return () => window.removeEventListener("comail:scroll", onScroll);
  }, []);

  // Auto mark read shortly after opening.
  useEffect(() => {
    if (!data || data.thread.unreadCount === 0) return;
    const t = setTimeout(() => {
      void performThreadAction("mark_read", [threadId]);
    }, 500);
    return () => clearTimeout(t);
  }, [data, threadId]);

  const position = visibleThreadIds.indexOf(threadId);

  if (isLoading) {
    return <div className="flex flex-1 items-center justify-center text-[13px] text-ink-faint">{t("common:loading")}</div>;
  }
  if ((isError || !data) && beta) {
    return (
      <div className={st.failed}>
        {t("thread:couldntLoad")}
        <Button size="sm" variant="secondary" onClick={() => openThread(null)}>
          {t("thread:backToList")}
        </Button>
      </div>
    );
  }
  if (isError || !data) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-3 text-[13px] text-ink-faint">
        {t("thread:couldntLoad")}
        <button className="text-accent" onClick={() => openThread(null)}>
          {t("thread:backToList")}
        </button>
      </div>
    );
  }

  const lastId = messages[messages.length - 1]?.id;
  // Where the on-open auto-scroll lands: the first unread message (start of
  // what's new), falling back to the newest one.
  // Picked once per thread: opening marks the thread read, and re-picking then
  // would swap the anchor to the newest message halfway through settling.
  if (anchorFor.current?.threadId !== threadId) {
    anchorFor.current = { threadId, id: messages.find((m) => !m.isRead && !m.isDraft)?.id ?? lastId };
  }
  if (unreadOnOpen.current?.threadId !== threadId) {
    unreadOnOpen.current = {
      threadId,
      ids: new Set(messages.filter((m) => !m.isRead && !m.isDraft).map((m) => m.id)),
    };
  }
  const openedUnread = unreadOnOpen.current.ids;
  const anchorId = messages.some((m) => m.id === anchorFor.current?.id) ? anchorFor.current.id : lastId;
  anchorIsFirstRef.current = anchorId === messages[0]?.id;
  // The message a reply will target, mirrored as a highlight so it's always
  // clear which one is selected. Defaults (nothing hovered/navigated yet) to
  // the latest incoming message - matching the keyboard `compose` fallback - so
  // the highlight and the reply target never disagree.
  const nonDraft = messages.filter((m) => !m.isDraft);
  const defaultTargetId =
    [...nonDraft].reverse().find((m) => !m.isOutgoing)?.id ??
    nonDraft[nonDraft.length - 1]?.id ??
    null;
  const selectedId = focusedMessageId ?? defaultTargetId;
  // Same message the U shortcut targets, so button and key never disagree.
  const unsubMsg = latestUnsubscribeMessage(messages);

  // Seed a reply composer with the AI's proposed answer, targeting the same
  // message a manual reply would (the highlighted one), quote and recipients
  // included - the user reviews and sends.
  const useProposedReply = async (text: string) => {
    const target =
      nonDraft.find((m) => m.id === selectedId) ??
      [...nonDraft].reverse().find((m) => !m.isOutgoing) ??
      nonDraft[nonDraft.length - 1];
    if (!target) return;
    try {
      const original = await prepareComposeSource(target, false);
      const ui = useUi.getState();
      if (ui.openThreadId !== threadId || ui.composer) return;
      openComposer({
        mode: "reply",
        replyTo: original,
        accountId: original.accountId,
        prefillBody: text,
      });
    } catch (err) {
      useUi.getState().pushToast({
        kind: "error",
        message: t("compose:sourceUnavailable", { detail: errorMessage(err) }),
      });
    }
  };

  const deleteDraft = async (draftId: number) => {
    const ui = useUi.getState();
    try {
      await deleteDrafts([draftId]);
      if (ui.editingDraftId === draftId) ui.closeComposer();
      ui.pushToast({ kind: "info", message: t("thread:draftDeleted"), durationMs: 2500 });
    } catch (err) {
      ui.pushToast({
        kind: "error",
        message: t("compose:discardFailed", { detail: errorMessage(err) }),
      });
    }
  };
  // Expansion follows explicit toggles, the last message, and unread state -   // NOT the selection, so hovering to pick a reply target never expands or
  // collapses a message. Keyboard nav (N/P) expands its target via the effect
  // below ("expand next/previous").
  const isExpanded = (id: number, isRead: boolean) => {
    if (overrides[id] !== undefined) return overrides[id];
    if (expandAll) return true;
    if (id === lastId) return true;
    return !isRead || openedUnread.has(id);
  };
  isExpandedRef.current = isExpanded;

  return (
    <div className={`co-fade-in relative flex min-h-0 min-w-0 flex-1 overflow-hidden ${panes ? "flex-col" : ""} ${beta ? st.screen : "bg-bg1"}`}>
      {/* Three panes keep the list in view beside the email: no way back
          needed (Esc still closes it). */}
      {!kit && !panes && (
        <IconButton
          icon="chevronLeft"
          size="md"
          label={t("thread:back")}
          title={`${t("thread:back")} (Esc)`}
          className="absolute top-3 left-3 z-10"
          onClick={() => openThread(null)}
        />
      )}
      {findSignal > 0 && (
        <FindInConversation key={`find-${threadId}`} scrollerRef={scrollerRef} focusSignal={findSignal} onClose={() => setFindSignal(0)} docked={panes} />
      )}
      {/* Keyed by thread so switching conversations (auto-advance after
          archive/delete included) replaces the scroll container outright -
          a fresh node is born at scrollTop 0, independent of how the engine
          times scroll clamping while async iframe bodies grow in. */}
      <div
        key={threadId}
        ref={scrollerRef}
        // BETA: the reader runs under the floating command bar, so anything
        // scrolled into view (an inline reply, a focused message) stops above it.
        // The classic back button floats at the top left: keep the subject
        // and messages clear of it when the column runs edge to edge.
        className={`min-w-0 flex-1 overflow-y-auto ${beta ? "scroll-pb-28" : ""} ${!kit && !panes ? "ps-12" : ""}`}
      >
      <div
        data-reader-column
        className={`mx-auto flex max-w-[860px] flex-col gap-4 px-6 pb-24 ${beta ? st.column : ""} ${kit ? "py-6" : "pt-4"}`}
      >
        {kit ? (
          <header className={st.header}>
            <div className={st.headerMain}>
              <Button size="sm" variant="ghost" icon="chevronLeft" className={st.back} onClick={() => openThread(null)}>
                {t("thread:back")}
                <Kbd size="sm">Esc</Kbd>
              </Button>
              <h1 className={st.subject}>
                {displaySubject(data.thread.subject) || t("thread:noSubject")}
                {data.thread.isStarred && <span className={st.star}>★</span>}
              </h1>
              <p className={st.meta}>
                <button type="button" className={st.metaLink} title={t("thread:jumpToLatest")} onClick={scrollToLatest}>
                  {t("thread:messages", { count: messages.length })}
                </button>
                <span aria-hidden="true">·</span>
                <span>{data.thread.accountEmail}</span>
                <span aria-hidden="true">·</span>
                <span>{relativeTime(data.thread.lastMessageAt)}</span>
                {unsubMsg && (
                  <>
                    <span aria-hidden="true">·</span>
                    <button
                      type="button"
                      className={st.metaLink}
                      title={t("thread:unsubscribeTitle")}
                      onClick={() => void unsubscribeFromMessage(unsubMsg)}
                    >
                      {t("thread:unsubscribe")}
                    </button>
                  </>
                )}
                {data.thread.snoozedUntil && data.thread.snoozedUntil > Date.now() && (
                  <Badge size="sm" tone="info" icon={<Icon name={isSetAside(data.thread.snoozedUntil) ? "pin" : "clock"} size={12} />}>
                    {isSetAside(data.thread.snoozedUntil) ? t("thread:asideBadge") : t("thread:snoozedBadge")}
                  </Badge>
                )}
                <FollowUpBadge threadId={threadId} at={data.thread.followUpAt} due={data.thread.followUpDue} />
              </p>
            </div>
            <div className={st.headerAside}>
              {position >= 0 && (
                <span className={st.position}>
                  {t("thread:positionOf", { pos: position + 1, total: visibleThreadIds.length })}
                </span>
              )}
              {!hasSummary && (
                <Button
                  size="sm"
                  variant="ai"
                  onClick={() => {
                    const cmd = getCommands().find((c) => c.id === "ai-summarize");
                    if (cmd) runAvailableCommand(cmd);
                  }}
                >
                  {t("thread:aiSummary.summarize")}
                  {hint("ai-summarize") && <Kbd size="sm">{hint("ai-summarize")}</Kbd>}
                </Button>
              )}
            </div>
          </header>
        ) : (
        <header className="flex items-start justify-between gap-4">
          <div className="min-w-0">
            <h1 className="text-[20px] leading-snug font-medium text-ink">
              {displaySubject(data.thread.subject) || t("thread:noSubject")}
              {data.thread.isStarred && <span className="ml-2 align-middle text-[15px] text-star">★</span>}
            </h1>
            <p className="mt-1 text-xs text-ink-faint">
              <button
                type="button"
                className="rounded-sm hover:text-ink-muted hover:underline"
                title={t("thread:jumpToLatest")}
                onClick={scrollToLatest}
              >
                {t("thread:messages", { count: messages.length })}
              </button>{" "}
              · {data.thread.accountEmail} · {relativeTime(data.thread.lastMessageAt)}
              {unsubMsg && (
                <>
                  {" · "}
                  <button
                    type="button"
                    className="rounded-sm hover:text-ink-muted hover:underline"
                    title={t("thread:unsubscribeTitle")}
                    onClick={() => void unsubscribeFromMessage(unsubMsg)}
                  >
                    {t("thread:unsubscribe")}
                  </button>
                </>
              )}
              {data.thread.snoozedUntil && data.thread.snoozedUntil > Date.now() && (
                <span className="ml-2 text-accent">
                  {isSetAside(data.thread.snoozedUntil) ? t("thread:asideBadge") : t("thread:snoozedBadge")}
                </span>
              )}
              <FollowUpBadge threadId={threadId} at={data.thread.followUpAt} due={data.thread.followUpDue} />
            </p>
          </div>
          {/* Thread actions, level with the subject. */}
          <div className="-mt-0.5 -mr-1.5 flex shrink-0 items-center gap-0.5">
            {position >= 0 && (
              <span className="mr-2 text-xs whitespace-nowrap text-ink-faint tabular-nums">
                {t("thread:positionOf", { pos: position + 1, total: visibleThreadIds.length })}
              </span>
            )}
            <HeaderAction icon="check" command="mark-done" label={t("common:action.done")} />
            <HeaderAction icon="clock" command="snooze" label={t("common:action.snooze")} />
            <HeaderAction icon="chevronUp" command="prev-thread" label={t("commands:title.prevThread")} />
            <HeaderAction icon="chevronDown" command="next-thread" label={t("commands:title.nextThread")} />
          </div>
        </header>
        )}

        {hasSummary && <AiThreadSummary key={threadId} threadId={threadId} onUseReply={useProposedReply} />}

        <div className={kit ? st.messages : "flex flex-col gap-1"}>
          {messages.map((m) => (
            <div
              key={m.id}
              data-message-id={m.id}
              ref={(el) => {
                if (m.id === lastId) lastMsgRef.current = el;
                if (m.id === anchorId) anchorRef.current = el;
              }}
              onMouseEnter={beta ? undefined : () => selectMessage(m.id)}
              onMouseDown={beta ? () => selectMessage(m.id) : undefined}
            >
              <MessageCard
                message={m}
                focused={selectedId === m.id}
                expanded={isExpanded(m.id, m.isRead)}
                onEditDraft={
                  m.isDraft && m.sendState !== "accepted"
                    ? (copy) => openConversationDraft({
                      draftId: m.id,
                      copy: copy || m.sendState === "unconfirmed" || m.sendState === "may_still_send",
                      messages: data.messages,
                    })
                    : undefined
                }
                onDeleteDraft={m.isDraft ? () => void deleteDraft(m.id) : undefined}
                onToggle={() => {
                  selectMessage(m.id);
                  setOverrides((o) => ({ ...o, [m.id]: !isExpanded(m.id, m.isRead) }));
                }}
              />
            </div>
          ))}
        </div>

        {inlineComposer && composer && (
          <InlineComposerAnchor>
            <Composer
              key={`${composer.mode}-${composer.replyTo?.id ?? "new"}-${composer.draftId ?? 0}`}
              state={composer}
              inline
            />
          </InlineComposerAnchor>
        )}

      </div>
      </div>
    </div>
  );
}

/** A classic header icon button that runs a keyboard command, its shortcut
 *  in the tooltip. */
function HeaderAction({ icon, command, label }: { icon: IconName; command: string; label: string }) {
  const hint = useShortcutHint();
  return (
    <IconButton
      icon={icon}
      label={label}
      title={withShortcut(label, hint(command))}
      onClick={() => {
        const cmd = getCommands().find((c) => c.id === command);
        if (cmd) runAvailableCommand(cmd);
      }}
    />
  );
}

/** Scrolls the inline reply into view when it appears, and keeps it there
 *  while it settles (AI reply suggestions load a moment later and push the
 *  footer down). Stops at the first scroll the user makes. */
function InlineComposerAnchor({ children }: { children: React.ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.scrollIntoView({ block: "nearest", behavior: "smooth" });
    let follow = true;
    const stop = () => {
      follow = false;
    };
    const ro = new ResizeObserver(() => {
      if (follow) el.scrollIntoView({ block: "nearest" });
    });
    ro.observe(el);
    const done = window.setTimeout(stop, 2500);
    window.addEventListener("wheel", stop, { passive: true, once: true });
    window.addEventListener("touchmove", stop, { passive: true, once: true });
    return () => {
      ro.disconnect();
      window.clearTimeout(done);
      window.removeEventListener("wheel", stop);
      window.removeEventListener("touchmove", stop);
    };
  }, []);
  return <div ref={ref}>{children}</div>;
}

/** A titled group inside the thread summary. */
function SummarySection({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="flex flex-col">
      <SectionLabel>{title}</SectionLabel>
      {children}
    </section>
  );
}

/**
 * The structured AI thread read, a collapsible block at the top of the
 * conversation (opened with Cmd/Ctrl+J). Key points, the one next action, a
 * timeline, and a proposed reply the user can drop straight into the composer.
 */
function AiThreadSummary({
  threadId,
  onUseReply,
}: {
  threadId: number;
  onUseReply: (text: string) => void;
}) {
  const { t } = useTranslation();
  const entry = useUi((s) => s.aiSummaries[threadId]);
  const set = useUi((s) => s.set);
  const [collapsed, setCollapsed] = useState(false);
  const summaryKey = useShortcutHint()("ai-summarize");
  const beta = useBetaUi();
  if (!entry) return null;

  const dismiss = () => {
    const cur = { ...useUi.getState().aiSummaries };
    delete cur[threadId];
    set({ aiSummaries: cur });
  };

  const s = entry.summary;
  const s_ = s;
  const suggestedEvent = s?.calendarSuggestion ?? null;
  const eventPrefill = suggestedEvent ? calendarPrefill(suggestedEvent) : null;

  const toggleLabel = collapsed ? t("thread:aiSummary.expand") : t("thread:aiSummary.collapse");

  if (beta) {
    // BETA: a plain kit surface (no gradient ring), sentence-case section titles.
    const section = (title: string, children: React.ReactNode) => (
      <section className={st.section}>
        <h3 className={st.sectionTitle}>{title}</h3>
        {children}
      </section>
    );
    return (
      <div data-testid="ai-summary" className="co-fade-in">
        <section className={st.summary}>
          <div className={st.summaryHead}>
            <button
              type="button"
              className={st.summaryToggle}
              onClick={() => setCollapsed((c) => !c)}
              aria-expanded={!collapsed}
              title={summaryKey ? t("thread:aiSummary.shortcutHint", { kbd: summaryKey }) : undefined}
            >
              <span className={st.summaryIcon}>
                <Icon name="sparkle" size={13} />
              </span>
              {t("thread:aiSummary.title")}
              {entry.pending && <Spinner />}
            </button>
            <IconButton
              icon={collapsed ? "chevronDown" : "chevronUp"}
              label={toggleLabel}
              size="xs"
              onClick={() => setCollapsed((c) => !c)}
            />
            <IconButton icon="close" label={t("thread:aiSummary.dismiss")} size="xs" onClick={dismiss} />
          </div>

          {collapsed ? null : entry.pending && !s_ ? (
            <div className={st.summaryNote}>{t("thread:aiSummary.pending")}</div>
          ) : !s_ ? (
            <div className={st.summaryNote}>{t("thread:aiSummary.empty")}</div>
          ) : (
            <div className={st.summaryBody}>
              {s_.keyPoints.length > 0 && (
                <ul className={st.points}>
                  {s_.keyPoints.map((p, i) => (
                    <li key={i} className={st.point}>
                      <span className={st.bullet} />
                      <span>{p}</span>
                    </li>
                  ))}
                </ul>
              )}

              {s_.nextAction &&
                section(t("thread:aiSummary.nextAction"), <p className={st.callout}>{s_.nextAction}</p>)}

              {s_.timeline.length > 0 &&
                section(
                  t("thread:aiSummary.timeline"),
                  <ol className={st.timeline}>
                    {s_.timeline.map((e, i) => (
                      <li key={i} className={st.event}>
                        <span className={st.rail}>
                          <span className={st.railDot} />
                          {i < s_.timeline.length - 1 && <span className={st.railLine} />}
                        </span>
                        <p className={st.eventText}>
                          <span className={st.actor}>{e.actor}</span> {e.event}
                        </p>
                      </li>
                    ))}
                  </ol>,
                )}

              {suggestedEvent &&
                eventPrefill &&
                section(
                  t("thread:aiSummary.calendarSuggestion"),
                  <div className={st.box}>
                    <p className={st.boxTitle}>{suggestedEvent.title}</p>
                    <p className={st.boxMeta}>
                      {new Date(eventPrefill.startsAt).toLocaleString(dateLocale(), {
                        dateStyle: "medium",
                        ...(suggestedEvent.allDay ? {} : { timeStyle: "short" as const }),
                      })}
                    </p>
                    {suggestedEvent.location && <p className={st.boxMuted}>{suggestedEvent.location}</p>}
                    <Button
                      size="sm"
                      variant="secondary"
                      icon="plus"
                      className={st.actionRow}
                      onClick={() => set({ eventCreate: { prefill: eventPrefill } })}
                    >
                      {t("thread:aiSummary.createEvent")}
                    </Button>
                  </div>,
                )}

              {s_.proposedReply &&
                section(
                  t("thread:aiSummary.proposedReply"),
                  <>
                    <p className={st.reply}>{s_.proposedReply}</p>
                    <Button
                      variant="primary"
                      size="sm"
                      className={st.actionRow}
                      onClick={() => onUseReply(s_.proposedReply!)}
                    >
                      {t("thread:aiSummary.useReply")}
                    </Button>
                  </>,
                )}
            </div>
          )}
        </section>
      </div>
    );
  }

  return (
    <div data-testid="ai-summary" className="co-fade-in">
      <AiSurface as="section" className="overflow-hidden">
        <div className="flex items-center gap-1 py-1.5 pr-1.5 pl-3.5">
          <button
            type="button"
            className="flex min-w-0 flex-1 items-center gap-2 py-0.5 text-left"
            onClick={() => setCollapsed((c) => !c)}
            aria-expanded={!collapsed}
            title={summaryKey ? t("thread:aiSummary.shortcutHint", { kbd: summaryKey }) : undefined}
          >
            <AiBadge label={t("thread:aiSummary.title")} className="text-sm" />
            {entry.pending && <Spinner className="co-ai-icon" />}
          </button>
          <IconButton
            icon={collapsed ? "chevronDown" : "chevronUp"}
            label={toggleLabel}
            size="xs"
            onClick={() => setCollapsed((c) => !c)}
          />
          <IconButton icon="close" label={t("thread:aiSummary.dismiss")} size="xs" onClick={dismiss} />
        </div>

        {collapsed ? null : entry.pending && !s ? (
          <div className="px-3.5 pt-1 pb-3.5 text-base text-ink-faint italic">{t("thread:aiSummary.pending")}</div>
        ) : !s ? (
          <div className="px-3.5 pt-1 pb-3.5 text-base text-ink-faint">{t("thread:aiSummary.empty")}</div>
        ) : (
        <div className="flex flex-col gap-4 px-3.5 pt-1 pb-3.5">
          {s.keyPoints.length > 0 && (
            <ul className="flex flex-col gap-1.5">
              {s.keyPoints.map((p, i) => (
                <li key={i} className="flex gap-2 text-base leading-snug text-ink">
                  <span className="mt-[0.5em] size-1 shrink-0 rounded-full bg-ink-faint" />
                  <span>{p}</span>
                </li>
              ))}
            </ul>
          )}

          {s.nextAction && (
            <SummarySection title={t("thread:aiSummary.nextAction")}>
              <p className="co-ai-fill rounded-control px-3 py-2 text-sm leading-snug text-ink">{s.nextAction}</p>
            </SummarySection>
          )}

          {s.timeline.length > 0 && (
            <SummarySection title={t("thread:aiSummary.timeline")}>
              <ol className="flex flex-col gap-2.5">
                {s.timeline.map((e, i) => (
                  <li key={i} className="relative flex gap-2.5 pl-1">
                    <span className="mt-1 flex flex-col items-center">
                      <span className="size-1.5 shrink-0 rounded-full bg-accent" />
                      {i < s.timeline.length - 1 && <span className="mt-1 w-px flex-1 bg-hairline" />}
                    </span>
                    <p className="text-sm leading-snug text-ink-muted">
                      <span className="font-medium text-ink">{e.actor}</span> {e.event}
                    </p>
                  </li>
                ))}
              </ol>
            </SummarySection>
          )}

          {suggestedEvent && eventPrefill && (
            <SummarySection title={t("thread:aiSummary.calendarSuggestion")}>
              <div className="rounded-control border border-hairline bg-bg0 px-3 py-2.5">
                <p className="text-sm font-medium text-ink">{suggestedEvent.title}</p>
                <p className="mt-1 text-xs leading-snug text-ink-muted">
                  {new Date(eventPrefill.startsAt).toLocaleString(dateLocale(), {
                    dateStyle: "medium",
                    ...(suggestedEvent.allDay ? {} : { timeStyle: "short" as const }),
                  })}
                </p>
                {suggestedEvent.location && (
                  <p className="mt-0.5 text-xs text-ink-faint">{suggestedEvent.location}</p>
                )}
                <Button
                  size="sm"
                  icon="plus"
                  className="mt-2"
                  onClick={() => set({ eventCreate: { prefill: eventPrefill } })}
                >
                  {t("thread:aiSummary.createEvent")}
                </Button>
              </div>
            </SummarySection>
          )}

          {s.proposedReply && (
            <SummarySection title={t("thread:aiSummary.proposedReply")}>
              <p className="rounded-control border border-hairline bg-bg0 px-3 py-2 text-sm leading-relaxed whitespace-pre-wrap text-ink-muted">
                {s.proposedReply}
              </p>
              <Button
                variant="primary"
                size="sm"
                className="mt-2 self-start"
                onClick={() => onUseReply(s.proposedReply!)}
              >
                {t("thread:aiSummary.useReply")}
              </Button>
            </SummarySection>
          )}
        </div>
        )}
      </AiSurface>
    </div>
  );
}

/** The thread's "remind me if no reply" (#188): when it's set for, or "No
 *  reply" once due, with a way to cancel it. */
function FollowUpBadge({ threadId, at, due }: { threadId: number; at?: number | null; due?: boolean }) {
  const { t } = useTranslation();
  if (at == null) return null;
  const when = new Date(at).toLocaleString(dateLocale(), {
    weekday: "short",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
  const cancel = async () => {
    try {
      await call("cancel_follow_up", { threadId });
      void queryClient.invalidateQueries({ queryKey: ["threads"] });
      void queryClient.invalidateQueries({ queryKey: ["thread", threadId] });
      useUi.getState().pushToast({ kind: "info", message: t("common:followUp.cancelled"), durationMs: 2500 });
    } catch (err) {
      useUi.getState().pushToast({ kind: "error", message: errorMessage(err) });
    }
  };
  return (
    <span className="ml-2 inline-flex items-center gap-1 align-middle">
      <Badge size="sm" tone={due ? "warning" : "info"} icon={<Icon name="bell" size={12} />}>
        {due ? t("common:followUp.noReply") : t("common:followUp.badge", { when })}
      </Badge>
      <button
        type="button"
        className="text-xs text-ink-faint underline-offset-2 hover:text-ink hover:underline"
        onClick={() => void cancel()}
      >
        {t("common:followUp.cancel")}
      </button>
    </span>
  );
}
