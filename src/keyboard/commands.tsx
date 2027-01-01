// Every command in the app, in one place. The keyboard registry, the command
// palette, and the shortcut help panel all read from this list.

import { displaySubject } from "../lib/subject";
import { openUrl } from "@tauri-apps/plugin-opener";
import i18n from "../i18n";
import { ASIDE_AT } from "../lib/aside";
import { toggleSidebar } from "../lib/sidebar";
import { createRuleFromThread } from "../lib/ruleFromThread";
import { printThread } from "../lib/print";
import { FOCUS_VIEW_MENU_EVENT, isBetaUi, toggleBetaFullWidth, toggleBetaUi } from "../lib/betaUi";
import { isReadingPane, toggleReadingPane } from "../lib/layout";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import { subscribeEvent } from "../ipc/events";
import { MOCK_MODE } from "../ipc/mock";
import type { Account, Address, Settings, ThreadDetail } from "../ipc/types";
import { addMonths, startOfDayMs, startOfMonth } from "../lib/calendarGrid";
import { addressName, IS_MAC, primaryCorrespondent } from "../lib/format";
import { syncNowAndRefresh } from "../lib/syncNow";
import { parsePartialAiSummary } from "../lib/summaryStream";
import { latestUnsubscribeMessage, unsubscribeThread } from "../lib/unsubscribe";
import { DEFAULT_ZOOM_PERCENT, stepZoom } from "../lib/zoom";
import { findCachedSummary } from "../queries/actions";
import { queryClient } from "../queries/client";
import { toggleMessageTranslation } from "../lib/translate";
import { updateSettings } from "../queries/settings";
import { activeMailView, useUi } from "../stores/ui";
import { allInboxTabs, buildCommandContext, inboxTabs, mailboxAction, type CommandCtx } from "./context";
import type { Command } from "./registry";

function changeZoom(step: -1 | 0 | 1) {
  void updateSettings(({ zoomPercent }) => {
    const next = step === 0 ? DEFAULT_ZOOM_PERCENT : stepZoom(zoomPercent, step);
    return next === zoomPercent ? null : { zoomPercent: next };
  });
}

/** Bridge for composer-scoped commands (composer owns the form state). */
export type ComposerAction =
  | "send"
  | "send_done"
  | "send_later"
  | "snippet"
  | "instant_send"
  | "attach"
  | "share_availability"
  | "ai"
  | "proofread"
  | "discard"
  | "quote_selection";

/** Optional payload some actions carry (e.g. the text to quote). */
type ComposerActionDetail = { action: ComposerAction; text?: string };

export function fireComposerAction(action: ComposerAction, text?: string) {
  window.dispatchEvent(
    new CustomEvent<ComposerActionDetail>("comail:composer-action", { detail: { action, text } }),
  );
}

export function onComposerAction(handler: (a: ComposerAction, text?: string) => void): () => void {
  const fn = (e: Event) => {
    const d = (e as CustomEvent<ComposerActionDetail>).detail;
    handler(d.action, d.text);
  };
  window.addEventListener("comail:composer-action", fn);
  return () => window.removeEventListener("comail:composer-action", fn);
}

/** Text selected in the thread (top document or an email-body iframe) but NOT
 *  inside an editable field like the composer. Read at keypress time - opening
 *  a composer moves focus and clears the selection. */
export function threadSelectionText(): string | null {
  const sel = document.getSelection();
  if (sel && !sel.isCollapsed) {
    const node = sel.anchorNode;
    const host = node instanceof Element ? node : node?.parentElement ?? null;
    const inEditable = host?.closest("[contenteditable='true'], input, textarea");
    if (!inEditable) {
      const text = sel.toString().trim();
      if (text) return text;
    }
  }
  // HTML email bodies render inside same-origin sandboxed iframes.
  for (const frame of document.querySelectorAll<HTMLIFrameElement>("iframe[data-app-iframe]")) {
    try {
      const s = frame.contentWindow?.getSelection();
      if (s && !s.isCollapsed) {
        const text = s.toString().trim();
        if (text) return text;
      }
    } catch {
      // cross-origin frame: not ours, skip
    }
  }
  return null;
}

const noOverlay = (ctx: CommandCtx) => !ctx.composerOpen && !ctx.paletteOpen && !ctx.panelOpen;
const mailList = (ctx: CommandCtx) => noOverlay(ctx) && ctx.inMailList;
/** The list's split tabs are on screen: on the list, or beside an open email
 *  in three panes. */
const splitTabsShown = (ctx: CommandCtx) =>
  mailList(ctx) || (noOverlay(ctx) && ctx.inConversation && isReadingPane());
const mailNavigation = (ctx: CommandCtx) => noOverlay(ctx) && (ctx.inMailList || ctx.inConversation);
/** Up / down walk the list: in the list itself, and beside an open email in three panes. */
const listArrows = (ctx: CommandCtx) =>
  mailList(ctx) || (noOverlay(ctx) && ctx.inConversation && isReadingPane());
const listOrConvo = (ctx: CommandCtx) => noOverlay(ctx) && ctx.hasTargets;
/**
 * Like noOverlay but treats the open palette as transparent, so the command
 * still lists in the palette (it runs against a fresh context after closing).
 */
const noPanel = (ctx: CommandCtx) => !ctx.composerOpen && !ctx.panelOpen;

/** True while an input/textarea has focus (native shortcuts should win there). */
function editableFocused(): boolean {
  const el = document.activeElement;
  if (!(el instanceof HTMLElement)) return false;
  return el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.isContentEditable;
}

/**
 * Tab / Shift+Tab cycle split tabs only while keyboard focus is "resting": on
 * the body, the offscreen focus sink, or an element that isn't itself a
 * focusable control (thread rows aren't). With an input or a real control
 * focused (a tab in the tab bar, a button, a link), Tab keeps its native
 * focus-navigation meaning.
 */
function splitCycleFocusOk(): boolean {
  const el = document.activeElement;
  if (!(el instanceof HTMLElement) || el === document.body) return true;
  if (editableFocused()) return false;
  // the registry's focus sink (aria-hidden, tabindex -1)
  if (el.getAttribute("aria-hidden") === "true" && el.tabIndex === -1) return true;
  return !el.matches(
    "a[href], button, select, summary, [role='tab'], [role='button'], [role='option'], [tabindex]:not([tabindex='-1'])",
  );
}

// ------------------------------------------------------------- Unsubscribe

/**
 * Whether to offer "Unsubscribe" for the focused/open thread. The cached thread
 * detail can only rule the command out, never in: an unopened thread has no
 * detail cached at all, so absence of a header there means "not known yet".
 * The backend gives the real answer when the command runs.
 */
function canUnsubscribe(ctx: CommandCtx): boolean {
  const threadId = ctx.targets[0];
  if (threadId == null) return false;
  const detail = queryClient.getQueryData<ThreadDetail>(["thread", threadId]);
  if (!detail) return true;
  return latestUnsubscribeMessage(detail.messages) != null;
}

function runUnsubscribe(ctx: CommandCtx) {
  const threadId = ctx.targets[0];
  if (threadId == null) return;
  void unsubscribeThread(threadId);
}

/** The message "Translate" acts on: the focused one, else the newest
 *  message someone else sent in the open thread. */
function translateTargetMessage(threadId: number | null, focusedId: number | null) {
  if (threadId == null) return null;
  const detail = queryClient.getQueryData<ThreadDetail>(["thread", threadId]);
  const messages = detail?.messages ?? [];
  return (
    messages.find((m) => m.id === focusedId && !m.isDraft) ??
    [...messages].reverse().find((m) => !m.isOutgoing && !m.isDraft) ??
    messages[messages.length - 1] ??
    null
  );
}

// ----------------------------------------------------------- Sender search

/** Main correspondent of the open/selected thread (never one of our own
 *  accounts) - target of "View all from this sender". */
function currentSender(ctx: CommandCtx): Address | null {
  const threadId = ctx.targets[0];
  if (threadId == null) return null;
  const summary = findCachedSummary(threadId);
  if (!summary) return null;
  const accounts = queryClient.getQueryData<Account[]>(["accounts"]) ?? [];
  const self = new Set(accounts.map((a) => a.email.toLowerCase()));
  return primaryCorrespondent(summary.participants, self);
}

// --------------------------------------------------------------- Calendar

/** Seed the event-create modal from the focused/open thread: subject becomes
 *  the title, everyone on the thread except our own accounts becomes an
 *  attendee (Superhuman's create-event-from-email). */
function eventPrefillFromThread(ctx: CommandCtx) {
  const threadId = ctx.targets[0];
  if (threadId == null) return undefined;
  const detail = queryClient.getQueryData<ThreadDetail>(["thread", threadId]);
  if (!detail) return undefined;
  const accounts = queryClient.getQueryData<Account[]>(["accounts"]) ?? [];
  const own = new Set(accounts.map((a) => a.email.toLowerCase()));
  const seen = new Set<string>();
  const attendees = [];
  for (const m of detail.messages) {
    for (const a of [m.from, ...m.to, ...m.cc]) {
      const e = a.email.toLowerCase();
      if (own.has(e) || seen.has(e)) continue;
      seen.add(e);
      attendees.push(a);
    }
  }
  const subject = detail.messages[0]?.subject ?? "";
  return {
    summary: displaySubject(subject),
    attendees,
  };
}

function shiftCalendar(dir: 1 | -1) {
  const s = useUi.getState();
  if (s.calendarScreen && !s.calendarDrawer && s.focusCalendarControls) {
    if (dir < 0) s.focusCalendarControls.previous();
    else s.focusCalendarControls.next();
    return;
  }
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const anchor = s.calendarFocusDay ?? today.getTime();
  if (!s.calendarDrawer && s.calendarScreen && s.calendarView === "month") {
    s.set({ calendarFocusDay: addMonths(startOfMonth(anchor), dir) });
    return;
  }
  const span = s.calendarDrawer ? (s.calendarDrawer === "week" ? 7 : 1) : s.calendarView === "day" ? 1 : 7;
  s.set({ calendarFocusDay: startOfDayMs(anchor, dir * span) });
}

function setCalendarView(view: "day" | "week") {
  const s = useUi.getState();
  if (s.focusCalendarControls) s.focusCalendarControls.setView(view);
  s.set({ calendarView: view });
}

/** Any calendar surface (peek drawer or full-screen week) showing. */
const calendarVisible = (ctx: CommandCtx) =>
  ctx.ui.calendarDrawer != null || ctx.ui.calendarScreen;

/** Open the join link of the next (or currently running) meeting. */
async function joinNextMeeting() {
  const push = useUi.getState().pushToast;
  const now = Date.now();
  try {
    const events = await call("list_events", { startMs: now - 3_600_000, endMs: now + 86_400_000 });
    const next = events
      .filter((ev) => ev.joinUrl && ev.status?.toUpperCase() !== "CANCELLED")
      .filter((ev) => (ev.endsAt ?? ev.startsAt + 1) > now)
      .sort((a, b) => a.startsAt - b.startsAt)[0];
    if (!next) {
      push({ kind: "info", message: i18n.t("commands:toast.noMeetingToJoin") });
      return;
    }
    if (MOCK_MODE) {
      push({ kind: "info", message: i18n.t("commands:toast.meetingLink", { url: next.joinUrl! }) });
      return;
    }
    await openUrl(next.joinUrl!);
  } catch (err) {
    push({ kind: "error", message: errorMessage(err) });
  }
}

// -------------------------------------------------------- Inbox split tabs

/** Cmd+1 through Cmd+9 follow the current visible inbox tab arrangement. */
function splitTabCommand(n: number): Command {
  const index = n - 1;
  return {
    id: `split-tab-${n}`,
    titleKey: "commands:title.goSplitTab",
    title: () => {
      const tab = inboxTabs()[index];
      return i18n.t("commands:title.goSplitTab", { name: tab ? tab.name : `#${n}` });
    },
    aliases: ["split tab", "inbox tab", "go to tab"],
    keys: [`mod+${n}`],
    section: "Go to",
    // Not while search is open - there ⌘/Ctrl+N jumps to the Nth result.
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen && !ctx.inSearch && inboxTabs().length > index,
    run: (ctx) => ctx.gotoSplitTab(index),
  };
}

// ------------------------------------------------------ Move to inbox tab

/** Inbox tabs a conversation can be moved into by hand, with their route keys
 *  (Gmail label folders are not routed tabs). */
function movableTabs(): { key: string; name: string }[] {
  return allInboxTabs().flatMap((tab) => {
    if (tab.labelId != null) return [{ key: `label:${tab.labelId}`, name: tab.name }];
    if (tab.splitId === -1) return [{ key: "important", name: tab.name }];
    if (tab.splitId === -2) return [{ key: "other", name: tab.name }];
    if (tab.splitId != null) return [{ key: `split:${tab.splitId}`, name: tab.name }];
    return [];
  });
}

/** The inbox tab on screen, as a movableTabs() key. */
function currentTabKey(): string | null {
  const { splitId, labelFilter, folderFilter } = useUi.getState();
  if (folderFilter != null) return null;
  if (labelFilter != null) return `label:${labelFilter}`;
  if (splitId === -1) return "important";
  if (splitId === -2) return "other";
  return splitId != null ? `split:${splitId}` : null;
}

/** "Move to tab: <name>" (#227): file the selected conversations into an
 *  inbox tab, where they stay whatever the rules or the AI say. One palette
 *  slot per tab, like "Go to label". */
function moveToTabCommand(i: number): Command {
  return {
    id: `move-to-tab-${i}`,
    titleKey: "commands:title.moveToTab",
    title: () => i18n.t("commands:title.moveToTab", { name: movableTabs()[i]?.name ?? "" }),
    aliases: ["move to tab", "move to split", "recategorize", "change tab", "file under"],
    keys: [],
    section: "Inbox",
    fixedKeys: true,
    // Inbox only: elsewhere (Archive, Sent, a label) the move would pin the
    // conversation's tab without bringing it back to the inbox. The tab being
    // looked at is skipped: its conversations are already there.
    when: (ctx) => {
      if (!ctx.hasTargets || ctx.panelOpen || ctx.composerOpen) return false;
      if (activeMailView(ctx.ui) !== "inbox") return false;
      const tab = movableTabs()[i];
      return tab != null && tab.key !== currentTabKey();
    },
    run: (ctx) => {
      const tab = movableTabs()[i];
      if (!tab) return;
      const ids = [...ctx.targets];
      call("move_to_tab", { threadIds: ids, tab: tab.key })
        .then(() => {
          useUi.getState().pushToast({
            kind: "info",
            message: i18n.t("commands:toast.movedToTab", { count: ids.length, name: tab.name }),
          });
          void queryClient.invalidateQueries({ queryKey: ["threads"] });
          void queryClient.invalidateQueries({ queryKey: ["thread"] });
          void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
          // The other tabs' rows at the top, and "why is this here".
          void queryClient.invalidateQueries({ queryKey: ["bundles"] });
          void queryClient.invalidateQueries({ queryKey: ["search"] });
          void queryClient.invalidateQueries({ queryKey: ["explainRoute"] });
          void queryClient.invalidateQueries({ queryKey: ["matchingSplit"] });
        })
        .catch((err) => useUi.getState().pushToast({ kind: "error", message: errorMessage(err) }));
    },
  };
}

// --------------------------------------------------------- Account filter

/** Ctrl+0 = all accounts, Ctrl+1 = first account, Ctrl+2 = second, …
 *  (macOS uses Ctrl so Cmd+N stays free for split tabs; other platforms Alt). */
function switchAccountCommand(n: number): Command {
  const isAll = n === 0;
  return {
    id: `account-filter-${n}`,
    titleKey: isAll ? "commands:title.switchAccountAll" : "commands:title.switchAccount",
    titleParams: isAll ? undefined : { n },
    aliases: isAll ? ["all accounts", "account filter"] : [`account ${n}`, "account filter"],
    keys: [IS_MAC ? `ctrl+${n}` : `alt+${n}`],
    section: "Go to",
    when: (ctx) => {
      if (ctx.composerOpen || ctx.panelOpen) return false;
      if (isAll) return true;
      const accounts = queryClient.getQueryData<Account[]>(["accounts"]) ?? [];
      return accounts.length >= n;
    },
    run: () => {
      const accounts = queryClient.getQueryData<Account[]>(["accounts"]) ?? [];
      const target = isAll ? null : accounts[n - 1]?.id;
      if (!isAll && target == null) return;
      useUi.getState().setAccountFilter(target ?? null);
    },
  };
}

// ------------------------------------------------------------ AI summarize

async function summarizeThread(threadId: number) {
  const ui = useUi.getState();
  if (ui.aiSummaries[threadId]?.pending) return;
  ui.set({ aiSummaries: { ...ui.aiSummaries, [threadId]: { pending: true } } });
  let raw = "";
  let unsubscribe = () => {};
  try {
    // Install the native listener before starting the command so even the first
    // response chunk can reach the already-visible sidebar.
    unsubscribe = await subscribeEvent("ai:summary:token", ({ threadId: id, delta }) => {
      if (id !== threadId) return;
      const entry = useUi.getState().aiSummaries[threadId];
      if (!entry?.pending) return;
      raw += delta;
      const partial = parsePartialAiSummary(raw);
      if (!partial) return;
      const cur = useUi.getState().aiSummaries;
      useUi.getState().set({
        aiSummaries: { ...cur, [threadId]: { pending: true, summary: partial } },
      });
    });
    const summary = await call("ai_summarize", { threadId });
    const cur = useUi.getState().aiSummaries;
    // Dismissing an in-flight summary is final; do not reopen it on completion.
    if (!cur[threadId]) return;
    useUi.getState().set({ aiSummaries: { ...cur, [threadId]: { pending: false, summary } } });
  } catch (err) {
    const cur = { ...useUi.getState().aiSummaries };
    const wasVisible = cur[threadId] != null;
    delete cur[threadId];
    useUi.getState().set({ aiSummaries: cur });
    if (wasVisible) {
      useUi.getState().pushToast({
        kind: "error",
        message: errorMessage(err),
      });
    }
  } finally {
    unsubscribe();
  }
}


// ------------------------------------------------------------- Label go-to

type CachedLabel = { id: number; name: string; position: number; isAuto?: boolean };

function cachedLabels(): CachedLabel[] {
  return (
    (queryClient.getQueryData<CachedLabel[]>(["labels"]) ?? [])
      .slice()
      .sort((a, b) => a.position - b.position)
  );
}

function gotoLabel(l: CachedLabel) {
  const ui = useUi.getState();
  if (l.isAuto) {
    // auto categories are inbox tabs
    ui.set({
      calendarScreen: false,
      view: "inbox",
      splitId: null,
      labelFilter: l.id,
      folderFilter: null,
      searchOpen: false,
      searchQuery: "",
      openThreadId: null,
      focusedMessageId: null,
      selection: [],
      selectedIndex: 0,
      selectedThreadId: null,
    });
  } else {
    ui.selectLabel(l.id);
  }
}

/** "Go to <label name>" - one palette slot per cached label. */
function labelSlotCommand(i: number): Command {
  return {
    id: `go-label-${i}`,
    titleKey: "commands:title.goLabel",
    title: () => {
      const l = cachedLabels()[i];
      return i18n.t("commands:title.goLabel", { name: l ? l.name : "" });
    },
    aliases: ["label", "go to label", "filter by label"],
    keys: [],
    section: "Go to",
    // Positional palette slots: a key here would follow whichever label
    // happens to sit in the slot.
    fixedKeys: true,
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen && cachedLabels().length > i,
    run: () => {
      const l = cachedLabels()[i];
      if (l) gotoLabel(l);
    },
  };
}

export const ALL_COMMANDS: Command[] = [
  // ------------------------------------------------------------- Triage
  {
    id: "mark-done",
    titleKey: "commands:title.markDone",
    aliases: ["archive", "done", "e"],
    keys: ["e"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.act("archive"),
  },
  {
    id: "unarchive",
    titleKey: "commands:title.moveToInbox",
    aliases: ["unarchive", "not done", "move to inbox"],
    keys: ["shift+e"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.act("unarchive"),
  },
  {
    id: "snooze",
    titleKey: "commands:title.snooze",
    aliases: ["remind me", "later", "h"],
    keys: ["h"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.openSnooze(),
  },
  {
    id: "set-aside",
    titleKey: "commands:title.setAside",
    aliases: ["aside", "keep", "park", "tray"],
    keys: ["shift+h"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.act("snooze", { wakeAt: ASIDE_AT }, i18n.t("commands:actionLabel.setAside")),
  },
  {
    id: "star",
    titleKey: "commands:title.starUnstar",
    aliases: ["favorite", "flag"],
    keys: ["s"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.toggleStar(),
  },
  {
    id: "read",
    titleKey: "commands:title.markReadUnread",
    aliases: ["unread", "read", "seen"],
    keys: ["u"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.toggleRead(),
  },
  {
    id: "trash",
    titleKey: "commands:title.moveToTrash",
    title: () => i18n.t(mailboxAction(activeMailView(useUi.getState()), "trash").labelKey ?? "commands:title.moveToTrash"),
    aliases: ["delete", "remove"],
    keys: ["#"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.act("trash"),
  },
  {
    id: "spam",
    titleKey: "commands:title.markAsSpam",
    title: () => i18n.t(mailboxAction(activeMailView(useUi.getState()), "spam").labelKey ?? "commands:title.markAsSpam"),
    aliases: ["junk", "report spam"],
    keys: ["!"],
    section: "Triage",
    when: listOrConvo,
    run: (ctx) => ctx.act("spam"),
  },
  {
    id: "select",
    titleKey: "commands:title.selectThread",
    aliases: ["multi-select", "check"],
    keys: ["x"],
    section: "Triage",
    when: mailList,
    run: (ctx) => {
      const id = ctx.ui.selectedThreadId ?? ctx.ui.visibleThreadIds[ctx.ui.selectedIndex];
      if (id != null && (!ctx.inSearch || ctx.ui.visibleThreadIds.includes(id))) {
        useUi.getState().toggleSelect(id);
        // Advance the cursor unless the user opted for Gmail-style toggle-in-place.
        const advance =
          queryClient.getQueryData<Settings>(["settings"])?.selectAdvance !== false;
        if (advance) ctx.moveCursor(1);
      }
    },
  },
  {
    id: "select-all",
    titleKey: "commands:title.selectAll",
    aliases: ["select all", "select everything"],
    keys: ["mod+a"],
    section: "Triage",
    when: (ctx) =>
      mailList(ctx) &&
      ctx.ui.visibleThreadIds.length > 0 &&
      !editableFocused(),
    run: () => {
      const s = useUi.getState();
      // Every visible thread. If they're already all selected, toggle off.
      const order = s.visibleThreadIds;
      const allSelected = order.length > 0 && order.every((id) => s.selection.includes(id));
      s.setSelection(allSelected ? [] : order);
    },
  },
  {
    id: "extend-selection-down",
    titleKey: "commands:title.extendSelectionDown",
    aliases: ["select down", "extend selection down"],
    keys: ["shift+arrowdown"],
    section: "Triage",
    when: (ctx) => mailList(ctx) && ctx.ui.visibleThreadIds.length > 0,
    run: () => useUi.getState().extendSelection(1),
  },
  {
    id: "extend-selection-up",
    titleKey: "commands:title.extendSelectionUp",
    aliases: ["select up", "extend selection up"],
    keys: ["shift+arrowup"],
    section: "Triage",
    when: (ctx) => mailList(ctx) && ctx.ui.visibleThreadIds.length > 0,
    run: () => useUi.getState().extendSelection(-1),
  },
  {
    id: "move-to-folder",
    titleKey: "commands:title.moveToFolder",
    aliases: ["move", "folder", "v"],
    keys: ["v"],
    section: "Triage",
    when: (ctx) => noPanel(ctx) && ctx.hasTargets,
    run: (ctx) => ctx.openMove(),
  },
  {
    id: "label",
    titleKey: "commands:title.label",
    aliases: ["label", "tag", "l"],
    keys: ["l"],
    section: "Triage",
    when: (ctx) => noPanel(ctx) && ctx.hasTargets,
    run: (ctx) => ctx.openLabel(),
  },
  {
    id: "unsubscribe",
    titleKey: "commands:title.unsubscribe",
    aliases: ["stop emails", "list unsubscribe", "opt out"],
    keys: [],
    keysFrom: "unsubscribe-key",
    section: "Triage",
    when: (ctx) => noPanel(ctx) && ctx.hasTargets && canUnsubscribe(ctx),
    run: runUnsubscribe,
  },
  {
    id: "unsubscribe-key",
    titleKey: "commands:title.unsubscribe",
    aliases: [],
    keys: ["mod+u"],
    section: "Triage",
    when: listOrConvo,
    run: runUnsubscribe,
    hiddenInPalette: true,
  },
  {
    id: "undo",
    titleKey: "commands:title.undo",
    aliases: ["revert", "oops"],
    keys: ["z", "mod+z"],
    shortcut: "Z",
    section: "Triage",
    run: (ctx) => ctx.undo(),
  },

  // ---------------------------------------------------------- Navigation
  {
    id: "next-thread",
    titleKey: "commands:title.nextThread",
    aliases: ["down"],
    // Arrows navigate messages inside an open thread (see next-message); J/K
    // stay on thread nav everywhere, so they still switch threads while reading.
    keys: ["j"],
    shortcut: "J",
    section: "Navigation",
    when: mailNavigation,
    run: (ctx) => ctx.moveCursor(1),
    hiddenInPalette: true,
  },
  {
    id: "prev-thread",
    titleKey: "commands:title.prevThread",
    aliases: ["up"],
    keys: ["k"],
    shortcut: "K",
    section: "Navigation",
    when: mailNavigation,
    run: (ctx) => ctx.moveCursor(-1),
    hiddenInPalette: true,
  },
  {
    // Arrow keys move the thread cursor in the list / search. Inside a
    // conversation they scroll the email instead (scroll-down below),
    // except in three panes, where the list sits beside the email and up /
    // down walk it, as in other three-pane mail apps (N / P still step
    // through messages).
    id: "list-down",
    titleKey: "commands:title.nextThread",
    aliases: [],
    keys: ["arrowdown"],
    section: "Navigation",
    when: listArrows,
    run: (ctx) => ctx.moveCursor(1),
    hiddenInPalette: true,
  },
  {
    id: "list-up",
    titleKey: "commands:title.prevThread",
    aliases: [],
    keys: ["arrowup"],
    section: "Navigation",
    when: listArrows,
    run: (ctx) => ctx.moveCursor(-1),
    hiddenInPalette: true,
  },
  {
    // Left / right mirror K / J: step the thread cursor, and (like J/K) keep
    // working inside an open conversation, where up/down are taken by messages.
    id: "prev-thread-arrow",
    titleKey: "commands:title.prevThread",
    aliases: [],
    keys: ["arrowleft"],
    section: "Navigation",
    when: mailNavigation,
    run: (ctx) => ctx.moveCursor(-1),
    hiddenInPalette: true,
  },
  {
    id: "next-thread-arrow",
    titleKey: "commands:title.nextThread",
    aliases: [],
    keys: ["arrowright"],
    section: "Navigation",
    when: mailNavigation,
    run: (ctx) => ctx.moveCursor(1),
    hiddenInPalette: true,
  },
  {
    id: "open-thread",
    titleKey: "commands:title.openThread",
    aliases: ["enter"],
    keys: ["enter"],
    section: "Navigation",
    when: mailList,
    run: (ctx) => ctx.openSelected(),
    hiddenInPalette: true,
  },
  {
    id: "back",
    titleKey: "commands:title.backClose",
    aliases: ["escape", "close"],
    keys: ["escape"],
    shortcut: "Esc",
    section: "Navigation",
    // Esc always closes whatever is on top, so it can't move elsewhere.
    fixedKeys: true,
    run: (ctx) => ctx.escape(),
    hiddenInPalette: true,
  },
  {
    id: "next-split",
    titleKey: "commands:title.nextSplit",
    aliases: ["cycle splits", "next tab"],
    keys: ["tab"],
    section: "Navigation",
    when: (ctx) =>
      splitTabsShown(ctx) && !ctx.inSearch && ctx.ui.view === "inbox" && splitCycleFocusOk(),
    run: (ctx) => ctx.cycleSplit(1),
  },
  {
    id: "prev-split",
    titleKey: "commands:title.prevSplit",
    aliases: ["previous tab"],
    keys: ["shift+tab"],
    section: "Navigation",
    when: (ctx) =>
      splitTabsShown(ctx) && !ctx.inSearch && ctx.ui.view === "inbox" && splitCycleFocusOk(),
    run: (ctx) => ctx.cycleSplit(-1),
  },
  {
    id: "find-in-conversation",
    titleKey: "commands:title.findInConversation",
    aliases: ["find", "find in email", "find in page", "find in conversation", "search in email"],
    keys: ["mod+f"],
    section: "Navigation",
    // Works while replying inline too: the bar searches the conversation.
    when: (ctx) => ctx.inConversation && !ctx.paletteOpen && !ctx.panelOpen,
    // The open conversation owns the find bar; it listens.
    run: () => window.dispatchEvent(new CustomEvent("comail:find")),
  },
  {
    id: "toggle-expand-all",
    titleKey: "commands:title.toggleExpandAll",
    aliases: ["expand all", "collapse all", "expand messages", "show all messages", "open all"],
    keys: [";"],
    section: "Navigation",
    when: (ctx) => noOverlay(ctx) && ctx.inConversation,
    // The open conversation owns which messages are expanded; it listens.
    run: () => window.dispatchEvent(new CustomEvent("comail:toggle-expand-all")),
  },
  {
    // Up / down scroll the open email, as in a browser or Gmail (#241); N / P
    // step between its messages. Settings > Shortcuts can give the arrows back
    // to Next / Previous message. Three panes keep the arrows on the list.
    id: "scroll-down",
    titleKey: "commands:title.scrollDown",
    aliases: ["scroll down"],
    keys: ["arrowdown"],
    section: "Navigation",
    when: (ctx) => noOverlay(ctx) && ctx.inConversation && !isReadingPane(),
    run: () => window.dispatchEvent(new CustomEvent("comail:scroll", { detail: 1 })),
    hiddenInPalette: true,
  },
  {
    id: "scroll-up",
    titleKey: "commands:title.scrollUp",
    aliases: ["scroll up"],
    keys: ["arrowup"],
    section: "Navigation",
    when: (ctx) => noOverlay(ctx) && ctx.inConversation && !isReadingPane(),
    run: () => window.dispatchEvent(new CustomEvent("comail:scroll", { detail: -1 })),
    hiddenInPalette: true,
  },
  {
    id: "next-message",
    titleKey: "commands:title.nextMessage",
    aliases: ["expand next"],
    keys: ["n"],
    section: "Navigation",
    when: (ctx) => noOverlay(ctx) && ctx.inConversation,
    run: (ctx) => ctx.nextMessage(1),
    hiddenInPalette: true,
  },
  {
    id: "prev-message",
    titleKey: "commands:title.prevMessage",
    aliases: ["expand previous"],
    keys: ["p"],
    section: "Navigation",
    when: (ctx) => noOverlay(ctx) && ctx.inConversation,
    run: (ctx) => ctx.nextMessage(-1),
    hiddenInPalette: true,
  },
  {
    id: "go-inbox",
    titleKey: "commands:title.goInbox",
    aliases: ["inbox"],
    keys: ["g i"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("inbox"),
  },
  {
    id: "go-starred",
    titleKey: "commands:title.goStarred",
    aliases: ["starred", "favorites"],
    keys: ["g s"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("starred"),
  },
  {
    id: "go-drafts",
    titleKey: "commands:title.goDrafts",
    aliases: ["drafts"],
    keys: ["g d"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("drafts"),
  },
  {
    id: "go-outbox",
    titleKey: "commands:title.goOutbox",
    aliases: ["outbox", "scheduled", "send later"],
    keys: [],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("outbox"),
  },
  {
    id: "go-sent",
    titleKey: "commands:title.goSent",
    aliases: ["sent"],
    keys: ["g t"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("sent"),
  },
  {
    id: "go-done",
    titleKey: "commands:title.goDone",
    aliases: ["archive", "done"],
    keys: ["g e"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("done"),
  },
  {
    id: "go-snoozed",
    titleKey: "commands:title.goSnoozed",
    aliases: ["reminders", "snoozed"],
    keys: ["g h"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("snoozed"),
  },
  {
    id: "go-trash",
    titleKey: "commands:title.goTrash",
    aliases: ["trash", "deleted"],
    keys: ["g #"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("trash"),
  },
  {
    id: "go-spam",
    titleKey: "commands:title.goSpam",
    aliases: ["spam", "junk"],
    keys: ["g !"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("spam"),
  },
  {
    id: "go-all",
    titleKey: "commands:title.goAll",
    aliases: ["all mail", "everything"],
    keys: ["g a"],
    section: "Go to",
    when: noOverlay,
    run: (ctx) => ctx.goto("all"),
  },
  {
    id: "go-subscriptions",
    titleKey: "commands:title.goSubscriptions",
    aliases: ["subscriptions", "unsubscribe", "newsletters"],
    keys: [],
    section: "Go to",
    when: noOverlay,
    run: () => useUi.getState().openSubscriptions(),
  },
  // Go to a label: one slot per cached label so titles stay live.
  ...Array.from({ length: 9 }, (_, i) => labelSlotCommand(i)),
  // Move to an inbox tab: one slot per tab.
  ...Array.from({ length: 16 }, (_, i) => moveToTabCommand(i)),

  // -------------------------------------------------------------- Compose
  {
    id: "compose",
    titleKey: "commands:title.compose",
    aliases: ["new email", "write"],
    keys: ["c"],
    section: "Compose",
    when: (ctx) => !ctx.composerOpen && !ctx.paletteOpen && !ctx.panelOpen,
    run: (ctx) => ctx.compose("new"),
  },
  {
    id: "reply",
    titleKey: "commands:title.reply",
    aliases: ["respond"],
    keys: ["r"],
    section: "Compose",
    when: listOrConvo,
    run: (ctx) => ctx.compose("reply"),
  },
  {
    // Enter with text selected in the thread: quote that passage instead of a
    // plain reply-all. Listed before reply-all so it wins when a selection
    // exists; falls through to reply-all otherwise. Works whether or not a
    // composer is already open (insert into it, else open a reply).
    id: "quote-selection",
    titleKey: "commands:title.quoteSelection",
    aliases: ["quote selection", "reply with quote"],
    keys: ["enter"],
    section: "Compose",
    when: (ctx) =>
      ctx.inConversation && !ctx.paletteOpen && !ctx.panelOpen && threadSelectionText() != null,
    run: (ctx) => {
      const text = threadSelectionText();
      if (!text) return;
      if (ctx.composerOpen) fireComposerAction("quote_selection", text);
      else ctx.compose("reply_all", text);
    },
    hiddenInPalette: true,
  },
  {
    id: "reply-all",
    titleKey: "commands:title.replyAll",
    aliases: ["respond all"],
    keys: ["enter"],
    shortcut: "↵",
    section: "Compose",
    when: (ctx) => noOverlay(ctx) && ctx.inConversation,
    run: (ctx) => ctx.compose("reply_all"),
  },
  {
    id: "forward",
    titleKey: "commands:title.forward",
    aliases: ["fwd"],
    keys: ["f"],
    section: "Compose",
    when: listOrConvo,
    run: (ctx) => ctx.compose("forward"),
  },
  {
    id: "send",
    titleKey: "commands:title.send",
    aliases: ["send now"],
    keys: ["mod+enter"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("send"),
  },
  {
    id: "send-done",
    titleKey: "commands:title.sendDone",
    aliases: ["send and archive"],
    keys: ["mod+shift+enter"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("send_done"),
  },
  {
    id: "send-later",
    titleKey: "commands:title.sendLater",
    aliases: ["schedule send", "delay"],
    keys: ["mod+shift+l"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("send_later"),
  },
  {
    id: "insert-snippet",
    titleKey: "commands:title.insertSnippet",
    aliases: ["snippet", "template"],
    keys: ["mod+;"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("snippet"),
  },
  {
    id: "instant-send",
    titleKey: "commands:title.instantSend",
    aliases: ["send immediately", "send without undo"],
    keys: ["mod+shift+z"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("instant_send"),
  },
  {
    id: "attach-files",
    titleKey: "commands:title.attachFiles",
    aliases: ["attachment", "add file", "upload"],
    keys: ["mod+shift+a"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("attach"),
  },
  {
    id: "discard-draft",
    titleKey: "commands:title.discardDraft",
    aliases: ["delete draft", "throw away", "cancel draft"],
    keys: ["mod+shift+backspace"],
    section: "Compose",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("discard"),
  },

  // ------------------------------------------------------------------- AI
  {
    id: "ai-write",
    titleKey: "commands:title.aiWrite",
    aliases: ["ai draft", "compose with ai", "generate reply"],
    keys: ["mod+j"],
    section: "AI",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("ai"),
  },
  {
    id: "ai-proofread",
    titleKey: "commands:title.aiProofread",
    aliases: ["proofread", "fix grammar", "copy edit", "check spelling"],
    keys: ["mod+shift+p"],
    section: "AI",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("proofread"),
  },
  {
    id: "ai-summarize",
    titleKey: "commands:title.aiSummarize",
    aliases: ["summary", "tldr", "summarize"],
    keys: ["mod+j"],
    section: "AI",
    when: (ctx) => noPanel(ctx) && ctx.inConversation,
    run: (ctx) => {
      const threadId = ctx.ui.openThreadId;
      if (threadId != null) void summarizeThread(threadId);
    },
  },


  {
    id: "translate-message",
    titleKey: "commands:title.translateMessage",
    aliases: ["translate", "translation", "show original", "dịch", "traducir", "traduire", "翻译"],
    keys: ["mod+shift+y"],
    section: "AI",
    when: (ctx) => noPanel(ctx) && ctx.inConversation,
    run: (ctx) => {
      const message = translateTargetMessage(ctx.ui.openThreadId, ctx.ui.focusedMessageId);
      if (message) toggleMessageTranslation(message, queryClient.getQueryData<Settings>(["settings"]));
    },
  },
  {
    id: "ask-ai",
    titleKey: "commands:title.askAi",
    aliases: ["ask", "ask inbox", "ask my email", "question", "rag"],
    keys: [],
    section: "AI",
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen,
    run: () => useUi.getState().openSearch({ mode: "ask" }),
  },
  {
    id: "copy-verification-code",
    titleKey: "commands:title.copyVerificationCode",
    aliases: ["otp", "2fa", "one-time code", "login code", "verification code", "copy code"],
    keys: [],
    section: "Triage",
    when: (ctx) => !ctx.composerOpen,
    run: async () => {
      const push = useUi.getState().pushToast;
      try {
        const found = await call("latest_verification_code", { maxAgeMinutes: 30 });
        if (!found) {
          push({ kind: "info", message: i18n.t("commands:toast.noVerificationCode") });
          return;
        }
        await navigator.clipboard.writeText(found.code);
        push({
          kind: "info",
          message: i18n.t("commands:toast.verificationCodeCopied", {
            code: found.code,
            sender: found.sender,
          }),
        });
      } catch (err) {
        push({ kind: "error", message: errorMessage(err) });
      }
    },
  },
  {
    id: "relabel-auto",
    titleKey: "commands:title.relabelAuto",
    aliases: ["auto labels", "recategorize", "reclassify mail"],
    keys: [],
    section: "AI",
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen,
    run: () => {
      const push = useUi.getState().pushToast;
      void call("relabel_auto", {})
        .then((n) => {
          push({ kind: "info", message: i18n.t("settings:splits.relabeled", { count: n }) });
          void queryClient.invalidateQueries({ queryKey: ["threads"] });
          void queryClient.invalidateQueries({ queryKey: ["unreadCounts"] });
        })
        .catch((err: unknown) => push({ kind: "error", message: errorMessage(err) }));
    },
  },

  // ------------------------------------------------------------- Calendar
  {
    id: "calendar-today",
    titleKey: "commands:title.calendarToday",
    aliases: ["today", "events", "agenda", "peek"],
    keys: ["0"],
    section: "Calendar",
    when: noPanel,
    run: () => useUi.getState().set({ calendarDrawer: "day", calendarFocusDay: null }),
  },
  {
    id: "calendar-week",
    titleKey: "commands:title.calendarWeek",
    aliases: ["week", "next 7 days", "upcoming", "open calendar"],
    keys: ["2", "m"],
    section: "Calendar",
    // On the calendar screen itself `m` belongs to the month toggle below.
    when: (ctx) => noPanel(ctx) && !ctx.ui.calendarScreen,
    run: () =>
      useUi
        .getState()
        .set({ calendarScreen: true, calendarDrawer: null, calendarFocusDay: null }),
  },
  {
    id: "calendar-day-view",
    titleKey: "commands:title.calendarDay",
    aliases: ["day", "day view"],
    keys: ["d"],
    section: "Calendar",
    when: (ctx) => noPanel(ctx) && ctx.ui.calendarScreen,
    run: () => setCalendarView("day"),
  },
  {
    id: "calendar-week-view",
    titleKey: "commands:title.calendarWeekView",
    aliases: ["week view"],
    keys: ["w"],
    section: "Calendar",
    when: (ctx) => noPanel(ctx) && ctx.ui.calendarScreen,
    run: () => setCalendarView("week"),
  },
  {
    id: "calendar-month-toggle",
    titleKey: "commands:title.calendarMonth",
    aliases: ["month", "month view", "toggle month"],
    keys: ["m"],
    section: "Calendar",
    when: (ctx) => noPanel(ctx) && ctx.ui.calendarScreen,
    run: () => useUi.getState().set({ calendarView: "month" }),
  },
  {
    id: "calendar-sidebar",
    titleKey: "commands:title.calendarSidebar",
    aliases: ["calendar sidebar", "mini calendar", "calendar list"],
    keys: ["\\"],
    section: "Calendar",
    when: (ctx) => noPanel(ctx) && ctx.ui.calendarScreen,
    run: () => {
      const s = useUi.getState();
      s.set({ calendarSidebar: !s.calendarSidebar });
    },
  },
  {
    id: "calendar-back-inbox",
    titleKey: "commands:title.calendarBackInbox",
    aliases: ["back to inbox"],
    keys: ["1"],
    section: "Calendar",
    hiddenInPalette: true,
    when: (ctx) => noPanel(ctx) && ctx.ui.calendarScreen,
    run: () => useUi.getState().set({ calendarScreen: false, calendarFocusDay: null }),
  },
  {
    id: "create-event",
    titleKey: "commands:title.createEvent",
    aliases: ["new event", "meeting", "schedule", "invite"],
    keys: ["b"],
    section: "Calendar",
    when: noPanel,
    run: (ctx) => useUi.getState().set({ eventCreate: { prefill: eventPrefillFromThread(ctx) } }),
  },
  {
    id: "calendar-prev",
    titleKey: "commands:title.calendarPrev",
    aliases: ["previous day", "previous week"],
    keys: ["-"],
    section: "Calendar",
    hiddenInPalette: true,
    when: (ctx) => noPanel(ctx) && calendarVisible(ctx),
    run: () => shiftCalendar(-1),
  },
  {
    id: "calendar-next",
    titleKey: "commands:title.calendarNext",
    aliases: ["next day", "next week"],
    keys: ["="],
    section: "Calendar",
    hiddenInPalette: true,
    when: (ctx) => noPanel(ctx) && calendarVisible(ctx),
    run: () => shiftCalendar(1),
  },
  {
    id: "calendar-jump-today",
    titleKey: "commands:title.calendarJumpToday",
    aliases: ["back to today"],
    keys: ["t"],
    section: "Calendar",
    hiddenInPalette: true,
    when: (ctx) => noPanel(ctx) && calendarVisible(ctx),
    run: () => {
      const s = useUi.getState();
      if (!s.calendarDrawer) s.focusCalendarControls?.today();
      s.set({ calendarFocusDay: null });
    },
  },
  {
    id: "join-next-meeting",
    titleKey: "commands:title.joinNextMeeting",
    aliases: ["join", "zoom", "meet", "video call"],
    keys: [],
    section: "Calendar",
    when: noPanel,
    run: () => void joinNextMeeting(),
  },
  {
    id: "share-availability",
    titleKey: "commands:title.shareAvailability",
    aliases: ["insert free times", "availability", "find time"],
    keys: ["mod+shift+s"],
    section: "Calendar",
    when: (ctx) => ctx.composerOpen,
    run: () => fireComposerAction("share_availability"),
  },

  // ---------------------------------------------- Inbox split tabs (Cmd+N)
  ...Array.from({ length: 9 }, (_, i) => splitTabCommand(i + 1)),

  // ------------------------------- Account filter (Ctrl+0 all, Ctrl+1..9)
  ...Array.from({ length: 10 }, (_, i) => switchAccountCommand(i)),

  // ----------------------------------------------------------------- Meta
  {
    id: "palette",
    titleKey: "commands:title.palette",
    aliases: ["commands", "command palette"],
    // "ctrl+k" is only distinct on macOS (mod = Cmd there); elsewhere Ctrl+K
    // already normalizes to "mod+k".
    keys: ["mod+k", "ctrl+k"],
    section: "Meta",
    run: (ctx) => useUi.getState().set({ paletteOpen: !ctx.paletteOpen }),
    hiddenInPalette: true,
  },
  {
    id: "search",
    titleKey: "commands:title.search",
    aliases: ["find", "lookup"],
    keys: ["/"],
    section: "Meta",
    when: (ctx) => !ctx.composerOpen && !ctx.paletteOpen && !ctx.panelOpen,
    run: () => useUi.getState().openSearch(),
  },
  {
    // ⌘F outside a conversation goes to Search. Inside one it finds in the
    // email instead (find-in-conversation), so the two are never live together.
    id: "search-find-key",
    titleKey: "commands:title.search",
    aliases: [],
    keys: ["mod+f"],
    section: "Meta",
    when: (ctx) => !ctx.inConversation && !ctx.composerOpen && !ctx.paletteOpen && !ctx.panelOpen,
    run: () => useUi.getState().openSearch(),
    hiddenInPalette: true,
  },
  {
    id: "view-from-sender",
    titleKey: "commands:title.viewFromSender",
    title: () => {
      const s = currentSender(buildCommandContext());
      return i18n.t("commands:title.viewFromSender", { name: s ? addressName(s) : "…" });
    },
    aliases: ["view all from this sender", "all from sender", "from sender", "sender emails", "search sender"],
    keys: [],
    section: "Go to",
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen && currentSender(ctx) != null,
    run: (ctx) => {
      const s = currentSender(ctx);
      if (!s) return;
      useUi.getState().openSearch({ query: `from:${s.email}`, focusList: true });
    },
  },
  {
    id: "help",
    titleKey: "commands:title.help",
    aliases: ["help", "keymap", "hotkeys"],
    keys: ["?"],
    shortcut: "?",
    section: "Meta",
    when: (ctx) => !ctx.composerOpen && !ctx.paletteOpen && !ctx.panelOpen,
    run: () => useUi.getState().set({ helpOpen: !useUi.getState().helpOpen }),
  },
  {
    id: "sync-now",
    titleKey: "commands:title.syncNow",
    aliases: ["refresh", "check mail"],
    keys: [],
    section: "Meta",
    run: () => {
      const accountId = useUi.getState().accountFilter;
      syncNowAndRefresh(accountId).catch((error) => {
        useUi.getState().pushToast({ kind: "error", message: errorMessage(error) });
      });
      useUi.getState().pushToast({ kind: "info", message: i18n.t("commands:toast.syncing"), durationMs: 1800 });
    },
  },
  {
    id: "open-settings",
    titleKey: "commands:title.openSettings",
    aliases: ["settings", "preferences", "accounts", "options"],
    keys: ["mod+,", "g ,"],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings" }),
  },
  {
    id: "zoom-in",
    titleKey: "commands:title.zoomIn",
    aliases: ["zoom in", "increase text size", "larger text"],
    keys: ["mod++", "mod+="],
    section: "Meta",
    run: () => changeZoom(1),
  },
  {
    id: "zoom-out",
    titleKey: "commands:title.zoomOut",
    aliases: ["zoom out", "decrease text size", "smaller text"],
    keys: ["mod+-"],
    section: "Meta",
    run: () => changeZoom(-1),
  },
  {
    id: "zoom-reset",
    titleKey: "commands:title.zoomReset",
    aliases: ["actual size", "reset text size", "default zoom"],
    keys: ["mod+0"],
    section: "Meta",
    run: () => changeZoom(0),
  },
  {
    id: "open-ai-settings",
    titleKey: "commands:title.openAiSettings",
    aliases: ["ai settings", "api key", "model", "openrouter", "trustedrouter", "aiapi.network", "provider"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings", settingsTab: "ai" }),
  },
  {
    id: "open-account-settings",
    titleKey: "commands:title.openAccountSettings",
    aliases: ["accounts", "add account", "oauth", "sign in", "signature"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings", settingsTab: "accounts" }),
  },
  {
    id: "open-shortcut-settings",
    titleKey: "commands:title.openShortcutSettings",
    aliases: ["keyboard shortcuts", "hotkeys", "keymap", "key bindings", "rebind keys", "change shortcuts"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings", settingsTab: "shortcuts" }),
  },
  {
    id: "toggle-beta-ui",
    titleKey: "commands:title.toggleBetaUi",
    aliases: ["beta", "new ui", "new design", "redesign"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen,
    run: toggleBetaUi,
  },
  {
    id: "toggle-reading-pane",
    titleKey: "commands:title.toggleReadingPane",
    aliases: ["three panes", "reading pane", "preview pane", "split view", "layout", "outlook"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen,
    run: toggleReadingPane,
  },
  {
    id: "toggle-beta-full-width",
    titleKey: "commands:title.toggleBetaFullWidth",
    aliases: ["full width", "full screen", "wide", "widen", "expand list", "narrow", "comfortable width"],
    keys: [],
    section: "Meta",
    when: (ctx) => isBetaUi() && !ctx.composerOpen && !ctx.panelOpen,
    run: toggleBetaFullWidth,
  },
  {
    id: "toggle-sidebar",
    titleKey: "commands:title.toggleSidebar",
    aliases: ["menu", "mailboxes", "folders", "drawer", "hamburger"],
    keys: ["mod+\\"],
    section: "Meta",
    when: (ctx) => !ctx.composerOpen && !ctx.panelOpen,
    // BETA has no sidebar: the same key opens the top-left view menu
    // (Inbox, Starred, Sent, ... Calendar), its stand-in.
    run: () => (isBetaUi() ? window.dispatchEvent(new Event(FOCUS_VIEW_MENU_EVENT)) : toggleSidebar()),
  },
  {
    id: "manage-snippets",
    titleKey: "commands:title.manageSnippets",
    aliases: ["snippets", "templates", "canned responses"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings", settingsTab: "snippets" }),
  },
  {
    id: "manage-labels",
    titleKey: "commands:title.manageLabels",
    aliases: ["labels", "tags", "colors"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings", settingsTab: "labels" }),
  },
  {
    id: "edit-splits",
    titleKey: "commands:title.editSplits",
    aliases: ["splits", "split rules", "inbox tabs"],
    keys: [],
    section: "Meta",
    when: (ctx) => !ctx.panelOpen,
    run: () => useUi.getState().set({ panel: "settings", settingsTab: "splits" }),
  },
  {
    id: "split-by-sender",
    titleKey: "commands:title.splitBySender",
    aliases: ["split by sender", "split by domain", "new split from thread", "split rule"],
    keys: [],
    section: "Inbox",
    when: (ctx) => ctx.hasTargets && !ctx.panelOpen && !ctx.composerOpen,
    run: (ctx) => useUi.getState().set({ splitTarget: ctx.targets[0] ?? null }),
  },
  {
    // #203: print the open conversation (or the one under the cursor). The
    // system dialog also saves it as a PDF.
    id: "print-thread",
    titleKey: "commands:title.printThread",
    aliases: ["print", "printer", "pdf", "save as pdf", "export pdf", "export to pdf"],
    keys: ["mod+p"],
    section: "Inbox",
    when: (ctx) => ctx.targets.length === 1 && !ctx.panelOpen && !ctx.composerOpen,
    run: (ctx) => {
      const id = ctx.targets[0];
      if (id != null) void runPrint(id);
    },
  },
  {
    // Just the message in focus, e.g. one invoice in a long conversation.
    id: "print-message",
    titleKey: "commands:title.printMessage",
    aliases: ["print message", "print this email", "pdf", "save message as pdf"],
    keys: [],
    section: "Inbox",
    when: (ctx) =>
      ctx.inConversation && ctx.targets.length === 1 && useUi.getState().focusedMessageId != null &&
      !ctx.panelOpen && !ctx.composerOpen,
    run: (ctx) => {
      const id = ctx.targets[0];
      const messageId = useUi.getState().focusedMessageId;
      if (id != null && messageId != null) void runPrint(id, messageId);
    },
  },
  {
    // #199: the thread menu's "Create rule…", for the open thread or the one
    // under the cursor. One sender seeds the rule, so it needs one thread.
    id: "create-rule-from-thread",
    titleKey: "commands:title.createRuleFromThread",
    aliases: ["create rule", "new rule", "add rule", "rule from sender", "automation", "filter"],
    keys: [],
    section: "Inbox",
    when: (ctx) => ctx.targets.length === 1 && !ctx.panelOpen && !ctx.composerOpen,
    run: (ctx) => {
      const id = ctx.targets[0];
      if (id != null) void createRuleFromThread(id);
    },
  },
  {
    id: "theme-snow",
    titleKey: "commands:title.themeSnow",
    aliases: ["light theme", "snow"],
    keys: [],
    section: "Meta",
    run: (ctx) => ctx.setTheme("snow"),
  },
  {
    id: "theme-carbon",
    titleKey: "commands:title.themeCarbon",
    aliases: ["dark theme", "carbon"],
    keys: [],
    section: "Meta",
    run: (ctx) => ctx.setTheme("carbon"),
  },
  {
    id: "theme-system",
    titleKey: "commands:title.themeSystem",
    aliases: ["auto theme", "follow system"],
    keys: [],
    section: "Meta",
    run: (ctx) => ctx.setTheme("system"),
  },
];

/** Print a conversation (or one message), with the user's remote-image choice. */
export async function runPrint(threadId: number, messageId?: number) {
  try {
    const settings = queryClient.getQueryData<Settings>(["settings"]);
    await printThread(threadId, { messageId, loadRemoteImages: settings?.loadRemoteImages === true });
  } catch (err) {
    useUi.getState().pushToast({ kind: "error", message: errorMessage(err) });
  }
}
