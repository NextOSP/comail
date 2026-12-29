// Command context: the single bag of state + verbs that keyboard commands
// (and the palette) execute against. Built fresh at dispatch time.

import i18n from "../i18n";
import { call } from "../ipc/commands";
import { errorMessage } from "../ipc/errors";
import type {
  Account,
  ActionKind,
  FolderInfo,
  ComposeMode,
  Label,
  MessageDetail,
  Settings,
  SplitRule,
  TabTotals,
  View,
} from "../ipc/types";
import { prepareComposeSource } from "../lib/composeSource";
import { gmailLabelFolders } from "../lib/gmailLabelTabs";
import { visibleInboxTabs } from "../lib/hideEmptyTabs";
import { activeInboxTabKey, inboxNavTab, inboxTabOrder } from "../lib/splitOrder";
import {
  deleteThreadDrafts,
  findCachedSummary,
  performThreadAction,
  undoLastAction,
} from "../queries/actions";
import { queryClient } from "../queries/client";
import { updateSettings } from "../queries/settings";
import type { ThreadDetail } from "../ipc/types";
import { activeMailView, SPLIT_IMPORTANT, useUi, workspaceScreen } from "../stores/ui";
import { hoverTarget, markPointerStale } from "./hoverTarget";
import { isReadingPane } from "../lib/layout";
import { escapeWasConsumed, withUndoHint } from "./registry";

/** Maps an action kind to its i18n key for the undo-toast label. */
const ACTION_LABEL_KEY: Partial<Record<ActionKind, string>> = {
  archive: "commands:actionLabel.markedDone",
  unarchive: "commands:actionLabel.movedToInbox",
  trash: "commands:actionLabel.movedToTrash",
  spam: "commands:actionLabel.markedAsSpam",
  not_spam: "commands:actionLabel.notSpam",
  snooze: "commands:actionLabel.snoozed",
  unsnooze: "commands:actionLabel.unsnoozed",
  move: "commands:actionLabel.moved",
};

/** Kinds that remove the thread from the current view (drive auto-advance). */
const ADVANCING: ActionKind[] = ["archive", "trash", "spam", "not_spam", "snooze", "move"];

export function mailboxAction(view: View | null, kind: "trash" | "spam") {
  if (kind === "trash" && view === "drafts") return { kind: "delete_drafts", labelKey: "thread:deleteDraft" } as const;
  if (kind === "trash" && view === "trash") return { kind: "delete_permanently", labelKey: "common:permanentDelete.title" } as const;
  if (kind === "spam" && view === "spam") return { kind: "not_spam", labelKey: "commands:actionLabel.notSpam" } as const;
  return { kind, labelKey: undefined };
}

export interface CommandCtx {
  ui: ReturnType<typeof useUi.getState>;
  inConversation: boolean;
  inMailList: boolean;
  inSearch: boolean;
  composerOpen: boolean;
  paletteOpen: boolean;
  /** a management panel (settings / snippets / splits) or the add-account modal is open */
  panelOpen: boolean;
  hasTargets: boolean;
  /** threads an action applies to: multi-select > open thread > the row
   *  under the mouse > cursor */
  targets: number[];
  act: (
    kind: ActionKind,
    params?: { wakeAt?: number; targetFolderId?: number },
    label?: string,
  ) => void;
  toggleStar: () => void;
  toggleRead: () => void;
  undo: () => void;
  goto: (view: View, splitId?: number | null) => void;
  moveCursor: (delta: number) => void;
  openSelected: () => void;
  nextMessage: (delta: number) => void;
  cycleSplit: (delta: number) => void;
  /** Jump straight to the visible inbox split tab at `index`. */
  gotoSplitTab: (index: number) => void;
  /** Open a composer. `prefillQuote` seeds a reply body with a leading
   *  blockquote (a passage selected from the thread). */
  compose: (mode: ComposeMode, prefillQuote?: string) => void;
  openSnooze: () => void;
  openMove: () => void;
  openLabel: () => void;
  escape: () => void;
  setTheme: (theme: "snow" | "carbon" | "system") => void;
}

function currentTargets(ui: ReturnType<typeof useUi.getState>): number[] {
  // Three panes keep the list beside an open email, so checked rows there
  // win over the email being read.
  if (ui.selection.length > 0 && (ui.openThreadId == null || isReadingPane())) return ui.selection;
  if (ui.openThreadId != null) return [ui.openThreadId];
  // The mouse resting on a list row makes that row the target (#143), until
  // the keyboard moves the cursor. Over a bundle row, the bundle's emails are
  // (#239), or nothing: never the cursor, which is a different email.
  const hovered =
    queryClient.getQueryData<Settings>(["settings"])?.hoverActions === false ? null : hoverTarget();
  if (hovered?.bundle) return hovered.ids;
  if (hovered != null && ui.visibleThreadIds.includes(hovered.ids[0])) return hovered.ids;
  if (ui.selectedThreadId != null) return [ui.selectedThreadId];
  return [];
}

/** Another inbox tab, while other tabs show as bundles on Important. */
function emptiedBundleTab(ui: ReturnType<typeof useUi.getState>): boolean {
  const settings = queryClient.getQueryData<Settings>(["settings"]);
  return (
    settings?.inboxUi === "avatar" &&
    settings.showBundles !== false &&
    ui.view === "inbox" &&
    ui.folderFilter == null &&
    (ui.labelFilter != null || (ui.splitId != null && ui.splitId !== SPLIT_IMPORTANT))
  );
}

/** After removing `removed` from view, advance the conversation / cursor. */
export function advanceAfter(removed: number[]) {
  // The rows below slide up under a still mouse; the next key should act on
  // the highlighted cursor, not on whichever email lands under the pointer.
  markPointerStale();
  const ui = useUi.getState();
  const removedSet = new Set(removed);
  const order = ui.visibleThreadIds;
  const anchor = ui.openThreadId ?? ui.selectedThreadId;
  const anchorIdx = anchor != null ? order.indexOf(anchor) : ui.selectedIndex;

  // Acting on another row (the one under the mouse, or a row of the list
  // beside an open email) leaves the cursor, and the open email, where they
  // are; only the index shifts with the rows that left.
  if (anchor != null && anchorIdx >= 0 && !removedSet.has(anchor)) {
    const kept = order.filter((id) => !removedSet.has(id)).indexOf(anchor);
    ui.set({ selectedIndex: Math.max(0, kept) });
    return;
  }

  let next: number | null = null;
  for (let i = Math.max(anchorIdx, 0) + 1; i < order.length; i++) {
    if (!removedSet.has(order[i])) {
      next = order[i];
      break;
    }
  }
  if (next == null) {
    for (let i = Math.max(anchorIdx, 0) - 1; i >= 0; i--) {
      if (!removedSet.has(order[i])) {
        next = order[i];
        break;
      }
    }
  }

  const remaining = order.filter((id) => !removedSet.has(id));
  const nextIdx = next != null ? Math.max(0, remaining.indexOf(next)) : 0;

  // An email opened from outside the list (a bundle's only email, #234; a
  // search hit) has no place in it to advance from: back to the list.
  if (ui.openThreadId != null && anchor === ui.openThreadId && anchorIdx < 0) {
    ui.set({ openThreadId: null, focusedMessageId: null });
    return;
  }
  // The last email of a tab shown as a bundle went: back to Important (#234).
  if (remaining.length === 0 && emptiedBundleTab(ui)) {
    ui.selectInboxTab({ splitId: SPLIT_IMPORTANT });
    return;
  }

  if (ui.openThreadId != null) {
    // auto-advance: show the next conversation, or fall back to the list
    ui.set({
      openThreadId: next,
      focusedMessageId: null,
      selectedThreadId: next,
      selectedIndex: nextIdx,
    });
  } else {
    ui.set({ selectedThreadId: next, selectedIndex: nextIdx });
  }
}

/** Move off threads an action is removing: open the next conversation, or
 *  return to the list when auto-advance is off. */
export function leaveThreads(removed: number[]) {
  const ui = useUi.getState();
  const autoAdvance =
    queryClient.getQueryData<Settings>(["settings"])?.autoAdvance !== false;
  if (!autoAdvance && ui.openThreadId != null && removed.includes(ui.openThreadId)) {
    // setting off: return to the list instead of opening the next thread
    ui.openThread(null);
  }
  advanceAfter(removed);
}

/** Run a thread action and, once accepted, toast it with Undo. */
export function performUndoableAction(
  kind: ActionKind,
  targets: number[],
  params?: Parameters<typeof performThreadAction>[2],
  labelOverride?: string,
) {
  const labelKey = ACTION_LABEL_KEY[kind];
  const label = labelOverride ?? (labelKey ? i18n.t(labelKey) : undefined);
  void performThreadAction(kind, targets, params).then((accepted) => {
    if (!accepted || !label) return;
    const n = targets.length;
    const labelWithCount = n > 1 ? `${label} (${n})` : label;
    useUi.getState().set({ lastUndo: { type: "action", label } });
    useUi.getState().pushToast({
      kind: "info",
      message: withUndoHint(labelWithCount),
      actionLabel: i18n.t("common:action.undo"),
      onAction: () => void undoLast(),
    });
  });
}

export async function undoLast() {
  const state = useUi.getState();
  const undo = state.lastUndo;
  if (!undo) {
    void undoLastAction();
    return;
  }
  if (undo.type !== "action") {
    undo.undo();
    return;
  }
  state.set({ lastUndo: null });
  const undone = await undoLastAction();
  state.pushToast({
    kind: undone ? "info" : "error",
    message: undone
      ? i18n.t("commands:undo.undone")
      : i18n.t("commands:undo.nothingToUndo"),
    durationMs: 2500,
  });
}

/** All inbox destinations, including empty tabs that can still receive mail. */
export function allInboxTabs() {
  const accountId = useUi.getState().accountFilter;
  const splits = queryClient.getQueryData<SplitRule[]>(["splits"]);
  const labels = queryClient.getQueryData<Label[]>(["labels"]);
  const settings = queryClient.getQueryData<Settings>(["settings"]);
  const folders = gmailLabelFolders(
    settings?.showGmailLabelTabs === true,
    accountId,
    queryClient.getQueryData<Account[]>(["accounts"]),
    queryClient.getQueryData<FolderInfo[]>(["folders", accountId]),
  );
  return inboxTabOrder(splits, labels, settings?.autoLabelsEnabled !== false, folders).map((item) => inboxNavTab(item, {
    important: i18n.t("inbox:split.important"),
    other: i18n.t("inbox:split.other"),
  }));
}

/** Match the tab bar's visibility and numbering for cycling and direct jumps. */
export function inboxTabs() {
  const { accountFilter, splitId, labelFilter, folderFilter } = useUi.getState();
  const settings = queryClient.getQueryData<Settings>(["settings"]);
  const totals = queryClient.getQueryData<TabTotals>(["unreadCounts", "tabTotals", accountFilter]);
  const activeKey = activeInboxTabKey(splitId, labelFilter, folderFilter);
  return visibleInboxTabs(allInboxTabs(), settings?.hideEmptyTabs ?? [], totals, activeKey);
}

/** The latest reply or forward asked for: a slower earlier one gives way. */
let composeRequest = 0;

export function buildCommandContext(targetsOverride?: number[]): CommandCtx {
  const ui = useUi.getState();
  const screen = workspaceScreen(ui);
  const panelOpen =
    ui.panel != null || ui.addAccountOpen || ui.attachmentPreview != null || ui.permanentDeleteTarget != null ||
    ui.archiveFolderPrompt != null;
  const mailCovered =
    panelOpen || ui.helpOpen || ui.eventCreate != null || ui.eventDetail != null ||
    ui.calendarDayList != null || ui.availabilityOpen || ui.snoozeTarget != null ||
    ui.moveTarget != null || ui.labelTarget != null || ui.splitTarget != null ||
    (ui.contextMenu != null && targetsOverride == null);
  const inConversation = !mailCovered && screen === "conversation";
  const inMailList = !mailCovered && (
    screen === "inbox" || (screen === "search" && ui.searchMode === "search" && ui.searchQuery.trim() !== "")
  );

  let targets: number[] = [];
  if (inConversation || inMailList) {
    // A row menu supplies its own targets. Global actions use the selection or cursor.
    targets = targetsOverride ?? currentTargets(ui);
    if (screen === "search" || (inMailList && targetsOverride != null)) {
      targets = targets.filter((id) => ui.visibleThreadIds.includes(id));
    }
  }

  const act: CommandCtx["act"] = (requested, params, labelOverride) => {
    if (targets.length === 0) return;
    const kind = requested === "trash" || requested === "spam"
      ? mailboxAction(activeMailView(ui), requested).kind
      : requested;
    if (kind === "delete_permanently") {
      useUi.getState().set({ permanentDeleteTarget: [...targets] });
      return;
    }
    const advancing = kind === "delete_drafts" || ADVANCING.includes(kind);
    if (advancing) leaveThreads(targets);
    // In Drafts, trash means "delete these drafts": the thread they reply to
    // stays put instead of going to Trash with them.
    if (kind === "delete_drafts") {
      if (ui.selection.length > 0) ui.clearSelection();
      void deleteThreadDrafts(targets)
        .then((n) =>
          useUi.getState().pushToast({
            kind: "info",
            message: i18n.t("thread:draftsDeleted", { count: n }),
            durationMs: 2500,
          }),
        )
        .catch((err: unknown) =>
          useUi.getState().pushToast({
            kind: "error",
            message: i18n.t("compose:discardFailed", { detail: errorMessage(err) }),
          }),
        );
      return;
    }
    if (ui.selection.length > 0) ui.clearSelection();
    performUndoableAction(kind, targets, params, labelOverride);
  };

  const toggleStar = () => {
    if (targets.length === 0) return;
    const first = findCachedSummary(targets[0]);
    act(
      first?.isStarred ? "unstar" : "star",
      undefined,
      i18n.t(
        first?.isStarred
          ? "commands:actionLabel.unstarred"
          : "commands:actionLabel.starred",
      ),
    );
  };

  const toggleRead = () => {
    if (targets.length === 0) return;
    const first = findCachedSummary(targets[0]);
    const unread = (first?.unreadCount ?? 0) > 0;
    act(
      unread ? "mark_read" : "mark_unread",
      undefined,
      i18n.t(
        unread
          ? "commands:actionLabel.markedRead"
          : "commands:actionLabel.markedUnread",
      ),
    );
  };

  const goto = (view: View, splitId?: number | null) => {
    useUi.getState().setView(view, splitId);
  };

  const moveCursor = (delta: number) => {
    markPointerStale();
    const state = useUi.getState();
    const order = state.visibleThreadIds;
    if (order.length === 0) return;

    if (state.openThreadId != null) {
      // J/K inside a conversation move across threads
      const idx = order.indexOf(state.openThreadId);
      const nextIdx = Math.min(
        order.length - 1,
        Math.max(0, (idx < 0 ? 0 : idx) + delta),
      );
      if (order[nextIdx] !== state.openThreadId) {
        state.set({
          openThreadId: order[nextIdx],
          focusedMessageId: null,
          selectedThreadId: order[nextIdx],
          selectedIndex: nextIdx,
        });
      }
      return;
    }

    const cur =
      state.selectedThreadId != null
        ? order.indexOf(state.selectedThreadId)
        : -1;
    const base =
      cur >= 0 ? cur : Math.min(state.selectedIndex, order.length - 1);
    const nextIdx = Math.min(order.length - 1, Math.max(0, base + delta));
    state.selectThread(nextIdx, order[nextIdx] ?? null);
  };

  const openSelected = () => {
    if (!inMailList) return;
    const state = useUi.getState();
    const id = state.selectedThreadId ?? state.visibleThreadIds[state.selectedIndex] ?? null;
    if (screen === "search" && (id == null || !state.visibleThreadIds.includes(id))) return;
    if (id != null) state.openThread(id);
  };

  const nextMessage = (delta: number) => {
    const state = useUi.getState();
    if (state.openThreadId == null) return;
    const detail = queryClient.getQueryData<ThreadDetail>([
      "thread",
      state.openThreadId,
    ]);
    if (!detail || detail.messages.length === 0) return;
    const ids = detail.messages.map((m) => m.id);
    const cur =
      state.focusedMessageId != null
        ? ids.indexOf(state.focusedMessageId)
        : ids.length - 1;
    const next = Math.min(ids.length - 1, Math.max(0, cur + delta));
    state.set({ focusedMessageId: ids[next], messageCursorSource: "keyboard" });
  };

  const cycleSplit = (delta: number) => {
    const state = useUi.getState();
    if (state.view !== "inbox") return;
    const tabs = inboxTabs();
    if (tabs.length === 0) return;
    const active = activeInboxTabKey(state.splitId, state.labelFilter, state.folderFilter);
    const cur = tabs.findIndex((tab) => tab.key === active);
    // From the unsplit inbox, enter at the first tab or last tab.
    const nextIndex = cur < 0 ? (delta > 0 ? 0 : tabs.length - 1) : cur + delta;
    state.selectInboxTab(tabs[(nextIndex + tabs.length) % tabs.length]);
  };

  const gotoSplitTab = (index: number) => {
    const tab = inboxTabs()[index];
    if (!tab) return;
    useUi.getState().set({
      calendarScreen: false,
      view: "inbox",
      splitId: tab.splitId ?? null,
      labelFilter: tab.labelId ?? null,
      folderFilter: tab.folderId ?? null,
      searchOpen: false,
      openThreadId: null,
      focusedMessageId: null,
      selectedIndex: 0,
      selectedThreadId: null,
      selection: [],
    });
  };

  const compose = (mode: ComposeMode, prefillQuote?: string) => {
    const state = useUi.getState();
    if (mode === "new") {
      state.openComposer({ mode: "new" });
      return;
    }
    const threadId = state.selectedThreadId != null && targets.includes(state.selectedThreadId)
      ? state.selectedThreadId : targets[0];
    if (threadId == null) return;
    const request = ++composeRequest;
    void (async () => {
      // From the list the detail usually isn't cached yet - fetch it so
      // replying from anywhere works.
      const detail = await queryClient.fetchQuery<ThreadDetail>({
        queryKey: ["thread", threadId],
        queryFn: () => call("get_thread", { threadId }),
        staleTime: 15_000,
      });
      const msgs = detail?.messages.filter((m) => !m.isDraft) ?? [];
      // Reply to the message the user has selected/focused (what the highlight
      // in the thread points at). Only when nothing is explicitly selected do
      // we fall back to the latest incoming message (or the last message if the
      // whole thread is ours).
      const focused =
        state.focusedMessageId != null
          ? msgs.find((m) => m.id === state.focusedMessageId)
          : undefined;
      const replyTo: MessageDetail | undefined =
        focused ??
        [...msgs].reverse().find((m) => !m.isOutgoing) ??
        msgs[msgs.length - 1];
      if (!replyTo) return;
      const original = await prepareComposeSource(replyTo, mode === "forward");
      const ui = useUi.getState();
      // The cursor is left out on purpose: it follows the mouse, so a nudge
      // while the email loads would drop the reply without a word. Going
      // somewhere else, or asking for another reply, does call it off.
      if (request !== composeRequest ||
          ui.composer !== state.composer ||
          ui.openThreadId !== state.openThreadId ||
          ui.view !== state.view ||
          workspaceScreen(ui) !== workspaceScreen(state) ||
          ui.focusedMessageId !== state.focusedMessageId) return;
      // The checked row is the email now open, no longer a target of its own.
      if (ui.selection.includes(threadId)) ui.clearSelection();
      ui.openComposer({
        mode,
        replyTo: original,
        accountId: replyTo.accountId,
        prefillQuote,
      });
    })().catch((err: unknown) => useUi.getState().pushToast({
      kind: "error",
      message: i18n.t("compose:sourceUnavailable", { detail: errorMessage(err) }),
    }));
  };

  const escape = () => {
    const state = useUi.getState();
    // esc-stack: palette > attachment-preview > event-detail > day-list > snooze/move/help > event-create/availability > calendar > subscriptions > add-account > panel > composer > conversation > search > selection > folder > unified folder > inbox tab
    if (state.paletteOpen) return state.set({ paletteOpen: false });
    if (state.contextMenu) return state.set({ contextMenu: null });
    // Focus lives inside the preview's sandboxed iframe (bounced to the app by
    // the iframe focus guard), so the modal's own onKeyDown can't see Esc -     // close it from the global stack instead.
    if (state.attachmentPreview) return state.set({ attachmentPreview: null });
    if (state.eventDetail) return state.set({ eventDetail: null });
    if (state.calendarDayList) return state.set({ calendarDayList: null });
    if (state.snoozeTarget) return state.set({ snoozeTarget: null });
    if (state.moveTarget) return state.set({ moveTarget: null });
    if (state.permanentDeleteTarget) return state.set({ permanentDeleteTarget: null });
    if (state.archiveFolderPrompt) return state.set({ archiveFolderPrompt: null });
    if (state.labelTarget) return state.set({ labelTarget: null });
    if (state.helpOpen) return state.set({ helpOpen: false });
    if (state.eventCreate) {
      if (state.eventCreateCloseRequest) return state.eventCreateCloseRequest();
      return state.set({ eventCreate: null });
    }
    if (state.availabilityOpen) return state.set({ availabilityOpen: false });
    if (state.panel === "settings") return state.set({ panel: null });
    if (state.calendarDrawer)
      return state.set({ calendarDrawer: null, calendarFocusDay: null });
    if (state.calendarScreen)
      return state.set({ calendarScreen: false, calendarFocusDay: null });
    if (state.subscriptionsScreen) return state.set({ subscriptionsScreen: false });
    if (state.addAccountOpen) return state.set({ addAccountOpen: false });
    if (state.panel) return state.set({ panel: null });
    if (state.composer) {
      if (state.composerConfirmOpen)
        return state.set({ composerConfirmOpen: false });
      if (state.composerDirty) return state.set({ composerConfirmOpen: true });
      return state.closeComposer();
    }
    if (state.openThreadId != null) return state.openThread(null);
    if (state.searchOpen)
      return state.set({
        searchOpen: false, searchQuery: "", selection: [], selectAnchorId: null,
        selectedIndex: 0, selectedThreadId: null, visibleThreadIds: [],
      });
    if (state.selection.length > 0) return state.clearSelection();
    // A user folder is a detour off the inbox; once nothing else is open, Esc
    // returns home to the default inbox rather than sitting on the folder.
    if (state.folderFilter != null) return state.setView("inbox");
    // So is a unified folder (Sent, Drafts, Starred, All mail...) (#221),
    // unless the key just closed a menu or popover there.
    if (state.view !== "inbox" && !escapeWasConsumed()) return state.setView("inbox");
    // Likewise another inbox tab (Newsletters, Other...): Esc steps back to
    // Important, unless the key just closed a menu or popover.
    if (
      state.view === "inbox" &&
      queryClient.getQueryData<Settings>(["settings"])?.escToPrimaryTab !== false &&
      !escapeWasConsumed()
    ) {
      const active = activeInboxTabKey(state.splitId, state.labelFilter, state.folderFilter);
      if (active != null && active !== "important") {
        const home = allInboxTabs().find((tab) => tab.splitId === SPLIT_IMPORTANT);
        if (home) return state.selectInboxTab(home);
      }
    }
  };

  const setTheme = (theme: "snow" | "carbon" | "system") => {
    void updateSettings({ theme });
  };

  return {
    ui,
    inConversation,
    inMailList,
    inSearch: screen === "search" || (inConversation && ui.searchOpen),
    composerOpen: ui.composer != null,
    paletteOpen: ui.paletteOpen,
    panelOpen,
    hasTargets: targets.length > 0,
    targets,
    act,
    toggleStar,
    toggleRead,
    undo: () => void undoLast(),
    goto,
    moveCursor,
    openSelected,
    nextMessage,
    cycleSplit,
    gotoSplitTab,
    compose,
    openSnooze: () => {
      if (targets.length > 0) useUi.getState().set({ snoozeTarget: targets });
    },
    openMove: () => {
      if (targets.length > 0) useUi.getState().set({ moveTarget: targets });
    },
    openLabel: () => {
      if (targets.length > 0) useUi.getState().set({ labelTarget: targets });
    },
    escape,
    setTheme,
  };
}
