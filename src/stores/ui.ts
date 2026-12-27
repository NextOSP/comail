import { create } from "zustand";
import type {
  MeetingProvider,
  Address,
  AiAutomationRule,
  AiThreadSummary,
  AttachmentMeta,
  CalendarEvent,
  CalendarEditSnapshot,
  ComposeMode,
  DraftAttachment,
  MessageDetail,
  Settings,
  SaveDraftArgs,
  SyncStatus,
  View,
} from "../ipc/types";
import { syncStatusMap } from "../lib/syncStatus";

export type CalendarView = "day" | "week" | "month";

/** What the attachment viewer is showing: the file at `index` among its
 *  message's siblings, plus who sent it (for the details panel). */
export interface AttachmentViewerState {
  items: AttachmentMeta[];
  index: number;
  from?: Address;
  date?: number;
  subject?: string;
}

/** calendarHidden key for events that live on no calendar (invites, local-only). */
export const HIDDEN_LOCAL_CALENDAR = -1;

/** Calendar view prefs survive reloads in localStorage (per-device). */
function loadCalendarPref<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw == null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

function saveCalendarPref(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // storage blocked: the pref just won't persist
  }
}

export type Screen =
  | "onboarding" | "inbox" | "conversation" | "search" | "compose" | "calendar" | "subscriptions";

/** Management panels opened from the command palette. */
export type PanelKind = "settings" | "snippets" | "splits" | "labels";

export type SettingsTab =
  | "appearance"
  | "theme"
  | "notifications"
  | "reading"
  | "compose"
  | "calendar"
  | "shortcuts"
  | "stats"
  | "splits"
  | "snippets"
  | "labels"
  | "ai"
  | "ai_automation"
  | "rag"
  | "mcp"
  | "accounts"
  | "sync"
  | "storage"
  | "about";

export interface ToastItem {
  id: number;
  /** Optional bold first line; `message` then reads as the explanation. */
  title?: string;
  message: string;
  kind: "info" | "error";
  /** label for the inline action button, e.g. "Undo" */
  actionLabel?: string;
  onAction?: () => void;
  /** optional second inline action, e.g. "Send now" */
  secondaryLabel?: string;
  onSecondary?: () => void;
  /** ms epoch when the toast auto-dismisses */
  expiresAt: number;
  /** total lifetime in ms (drives the countdown progress bar) */
  durationMs?: number;
  /** show a live countdown of remaining seconds (undo send) */
  countdown?: boolean;
  /** 0..1 determinate progress; null = indeterminate; undefined = hidden. */
  progress?: number | null;
  /** How many times the same plain toast arrived while it was showing (2+ shows "×N"). */
  repeat?: number;
}

export interface ComposerState {
  mode: ComposeMode;
  draftId?: number;
  accountId?: number;
  /** message being replied to / forwarded */
  replyTo?: MessageDetail;
  prefillBody?: string;
  /** Plain text (usually a passage selected from the thread) to seed the body
   *  as a leading blockquote. Ignored when `initial` is present (reopened draft). */
  prefillQuote?: string;
  initial?: {
    to?: Address[];
    cc?: Address[];
    bcc?: Address[];
    subject?: string;
    /** plain-text body (legacy drafts, mailto prefills) */
    body?: string;
    /** rich body; wins over `body` when present */
    bodyHtml?: string;
    attachments?: DraftAttachment[];
  };
  /** A send time the draft keeps without being scheduled (#218). */
  plannedSend?: { at: number; done: boolean };
  /** The draft's own choice about open tracking; null follows the setting. */
  trackOpens?: boolean | null;
}

/** Open the writer's saved body and durable attachment paths, including after Undo Send. */
export function savedComposer(draft: SaveDraftArgs, replyTo?: MessageDetail, copy = false): ComposerState {
  return {
    mode: ["reply", "reply_all", "forward"].includes(draft.mode) ? draft.mode : "new",
    draftId: copy ? undefined : draft.draftId ?? undefined,
    accountId: draft.accountId,
    replyTo,
    initial: {
      to: draft.to,
      cc: draft.cc,
      bcc: draft.bcc,
      subject: draft.subject,
      body: draft.bodyText,
      bodyHtml: draft.bodyHtml ?? undefined,
      attachments: draft.attachments,
    },
    plannedSend: draft.plannedSendAt != null && !copy
      ? { at: draft.plannedSendAt, done: draft.plannedDone === true }
      : undefined,
    trackOpens: draft.trackOpens,
  };
}


/** What Z undoes next. */
export type Undoable =
  | { type: "action"; label: string }
  | { type: "calendarDelete"; undo: () => void }
  | { type: "send"; actionId: number; reopen: { draftId: number; replyTo?: MessageDetail }; undo: () => void };

/**
 * splitId convention: -1 implicit "Important", -2 implicit "Other",
 * >0 custom SplitRule id, null = unsplit view.
 */
export const SPLIT_IMPORTANT = -1;
export const SPLIT_OTHER = -2;

interface UiState {
  onboardingOpen: boolean;
  view: View;
  splitId: number | null;
  accountFilter: number | null;
  /** when set, the thread list is filtered to this label (across all folders) */
  labelFilter: number | null;
  /** when set, the thread list shows one IMAP user folder's contents */
  folderFilter: number | null;

  /** Thread ids in current list order (synced by ThreadOrderSync). */
  visibleThreadIds: number[];
  /** Inline bundles: keys of the bundles opened in place in the Important list. */
  expandedBundles: ReadonlySet<string>;

  selectedIndex: number;
  selectedThreadId: number | null;
  openThreadId: number | null;
  /** message focused inside the conversation - the reply target (hover, click,
   *  or N/P keyboard). */
  focusedMessageId: number | null;
  /** how focusedMessageId was last set; keyboard nav scrolls it into view,
   *  pointer selection (hover/click) must not, or the view would jump. */
  messageCursorSource: "keyboard" | "pointer";

  selection: number[]; // multi-select (X)
  /** anchor row for Shift+click / drag range selection (thread id) */
  selectAnchorId: number | null;

  paletteOpen: boolean;
  helpOpen: boolean;
  /** left mailbox drawer (hamburger) */
  sidebarOpen: boolean;
  sidebarPinned: boolean;
  /** which management panel is open (settings / snippets / splits) */
  panel: PanelKind | null;
  /** which Settings tab to open with (consumed once by SettingsPanel) */
  settingsTab: SettingsTab | null;
  /** thread id the quick-split popover targets; null = closed */
  splitTarget: number | null;
  /** show the add-account (onboarding) form as a modal on demand */
  addAccountOpen: boolean;
  composer: ComposerState | null;
  composerDirty: boolean;
  composerSession: number;
  composerRequest: number;
  composerDestination: (() => void) | null;
  composerConfirmOpen: boolean;
  /** id of the draft the open composer is editing (set on first save; hides its card in the thread) */
  editingDraftId: number | null;
  /** thread ids the snooze popover targets; null = closed */
  snoozeTarget: number[] | null;
  /** thread ids the move-to-folder popover targets; null = closed */
  moveTarget: number[] | null;
  permanentDeleteTarget: number[] | null;
  /** Archiving failed because these threads' accounts have no Archive folder:
   *  the threads to archive once the user agrees to create one; null = closed */
  archiveFolderPrompt: { threadIds: number[]; accountIds: number[] } | null;
  /** thread ids the label popover targets; null = closed */
  labelTarget: number[] | null;
  /** right-click context menu on a thread row; null = closed */
  /** A rule to open in Settings › Rules & automations ("Create rule…" on a
   *  thread); the rules editor takes it once. */
  ruleSeed: AiAutomationRule | null;
  contextMenu: {
    x: number;
    y: number;
    /** threads the menu acts on (the right-clicked row, or the active selection) */
    targets: number[];
    /** read/star state of the anchor row, so the menu can label its toggles */
    unread: boolean;
    starred: boolean;
  } | null;
  /** calendar peek drawer: today / next 7 days */
  calendarDrawer: "day" | "week" | null;
  /** full-screen week calendar (the `2` view) */
  calendarScreen: boolean;
  /** full-screen list of bulk senders to unsubscribe from */
  subscriptionsScreen: boolean;
  /** layout of the full-screen calendar (`d` / `w` / `m`) */
  calendarView: CalendarView;
  focusCalendarControls: { previous(): void; next(): void; today(): void; setView(view: "day" | "week"): void } | null;
  pendingCalendarDeletes: number[];
  /** full-screen calendar's left sidebar (mini month + calendar list), `\` */
  calendarSidebar: boolean;
  /** calendar ids hidden from the calendar views (view-only, not sync);
   *  HIDDEN_LOCAL_CALENDAR stands for events with no calendar */
  calendarHidden: number[];
  /** month view's "+N more" day list, anchored near the clicked cell */
  calendarDayList: { day: number; anchor: { x: number; y: number; w: number; h: number } } | null;
  /** day the drawer anchors on (ms day-start); null = today */
  calendarFocusDay: number | null;
  /** event-create modal; `prefill` seeds the form (create-from-email);
   *  `eventId` switches it into edit mode for that event */
  eventCreate: {
    eventId?: number;
    editSeries?: boolean;
    expected?: CalendarEditSnapshot;
    prefill?: {
      summary?: string;
      attendees?: Address[];
      startsAt?: number;
      endsAt?: number;
      description?: string;
      location?: string;
      joinUrl?: string;
      meetingProvider?: MeetingProvider;
      allDay?: boolean;
      accountId?: number;
      /** editing: the calendar the event lives on (shown read-only) */
      calendarId?: number | null;
    };
  } | null;
  eventCreateCloseRequest: (() => void) | null;
  /** event-detail popover, anchored near the clicked rect when given */
  eventDetail: {
    event: CalendarEvent;
    anchor?: { x: number; y: number; w: number; h: number };
  } | null;
  /** share-availability picker (inserts free times into the open composer) */
  availabilityOpen: boolean;
  /** attachment viewer (safe in-app preview); null = closed */
  attachmentPreview: AttachmentViewerState | null;
  /** AI thread summaries cached per thread id (kept until dismissed) */
  aiSummaries: Record<number, { pending: boolean; summary?: AiThreadSummary }>;

  searchOpen: boolean;
  searchMode: "search" | "ask";
  /** one-shot: land on the results (not the query box) so triage keys work
   *  immediately. Set when a query is pushed in from elsewhere, e.g. the
   *  palette's "View all from this sender". Consumed by SearchScreen. */
  searchFocusList: boolean;
  searchQuery: string;
  /** Restore the original request when leaving the mailbox that supplied the generated addresses. */
  generatedSearchFilter: { request: string; query: string } | null;

  theme: Settings["theme"];
  keySequence: string;
  toasts: ToastItem[];
  offline: boolean;
  /** Authoritative synchronization state, keyed by account id. */
  syncStatuses: Record<number, SyncStatus>;
  lastUndo: Undoable | null;

  // actions
  set: (partial: Partial<UiState>) => void;
  replaceSyncStatuses: (statuses: SyncStatus[]) => void;
  upsertSyncStatus: (status: SyncStatus) => void;
  setView: (view: View, splitId?: number | null) => void;
  openSearch: (options?: { mode?: "search" | "ask"; query?: string; focusList?: boolean }) => void;
  openSubscriptions: () => void;
  /** Filter the list by a label (null clears back to the current view). */
  selectLabel: (labelId: number | null) => void;
  /** Show one IMAP user folder's contents (null clears back to the current view). */
  selectFolder: (folderId: number | null) => void;
  /** Switch the inbox tab: a split (Important/Other/custom) or an auto-label tab. */
  selectInboxTab: (tab: { splitId?: number; labelId?: number; folderId?: number }) => void;
  /** Inline bundles: open or close one bundle in place. */
  toggleBundle: (key: string) => void;
  selectThread: (index: number, id: number | null) => void;
  openThread: (id: number | null) => void;
  toggleSelect: (id: number) => void;
  /** Replace the whole selection with the given ids (deduped). */
  setSelection: (ids: number[]) => void;
  /** Select the contiguous range from the anchor to targetId (over visibleThreadIds). */
  selectRange: (targetId: number, additive: boolean) => void;
  /** Shift+Arrow: move the cursor by delta and select the range from the anchor. */
  extendSelection: (delta: 1 | -1) => void;
  clearSelection: () => void;
  /**
   * Switch the account scope. A real change drops state that belonged to the
   * old scope (a folder id is per-account; the row cursor/selection index into
   * a different list); re-picking the current scope is a no-op.
   */
  setAccountFilter: (accountId: number | null) => void;
  /** `here` keeps the composer in this window even when a compose router
   *  (Settings > separate window) would move it out. */
  openComposer: (
    next: ComposerState | (() => Promise<ComposerState | undefined>),
    opts?: { here?: boolean },
  ) => void;
  closeComposer: (confirmedDestination?: (() => void) | null) => void;
  pushToast: (t: Omit<ToastItem, "id" | "expiresAt"> & { durationMs?: number }) => number;
  /** Mutate an existing toast in place (e.g. live download progress). No-op if gone. */
  updateToast: (id: number, partial: Partial<Omit<ToastItem, "id">>) => void;
  dismissToast: (id: number) => void;
}

let toastSeq = 1;

/** Decides whether a composer opens somewhere else (a separate window);
 *  returns true when it took the composer. Installed by the main window. */
type ComposerRouter = (next: ComposerState) => boolean;
let composerRouter: ComposerRouter | null = null;

export function setComposerRouter(router: ComposerRouter | null): () => void {
  composerRouter = router;
  return () => {
    if (composerRouter === router) composerRouter = null;
  };
}
const toastTimers = new Map<number, ReturnType<typeof setTimeout>>();

/**
 * Preview flag: force the first-run guided setup regardless of saved accounts.
 * Bake `VITE_ONBOARDING=1` into a run or build (`VITE_ONBOARDING=1 pnpm tauri
 * build`) to show it in a packaged app; in dev, `?onboarding` on the URL also
 * works. A normal shipping build leaves this off.
 */
export const PREVIEW_ONBOARDING =
  import.meta.env.VITE_ONBOARDING === "1" ||
  (import.meta.env.DEV &&
    typeof window !== "undefined" &&
    new URLSearchParams(window.location?.search).has("onboarding"));

/** The main workspace beneath dialogs. An inline reply keeps its reader visible. */
export function workspaceScreen(ui: UiState): Screen {
  if (ui.onboardingOpen) return "onboarding";
  if (ui.composer != null && ui.composer.replyTo == null) return "compose";
  if (ui.calendarScreen) return "calendar";
  if (ui.subscriptionsScreen) return "subscriptions";
  if (ui.openThreadId != null) return "conversation";
  return ui.searchOpen ? "search" : "inbox";
}

/** A reader opened from global search inherits search actions, regardless of
 * the mailbox selected in the sidebar. */
export function activeMailView(ui: UiState): View | null {
  const screen = workspaceScreen(ui);
  return !ui.searchOpen && (screen === "inbox" || screen === "conversation") ? ui.view : null;
}

/** Every navigation that sets calendarScreen (to show it or to go back to
 * mail) also leaves Subscriptions, unless it names that screen itself. */
function leaveSubscriptions(change: Partial<UiState>): Partial<UiState> {
  return "calendarScreen" in change && !("subscriptionsScreen" in change)
    ? { ...change, subscriptionsScreen: false }
    : change;
}

/** Keep the editor mounted until the writer decides what to do with unsaved changes. */
function preserveComposer(state: UiState, change: Partial<UiState>): Partial<UiState> {
  if (!state.composer) return change;
  const parent = state.composer.replyTo;
  const replacing = change.composer !== undefined && change.composer !== state.composer;
  const leavingReader = parent && (
    (change.openThreadId !== undefined && change.openThreadId !== parent.threadId)
    || change.calendarScreen === true || change.subscriptionsScreen === true
    || change.onboardingOpen === true
  );
  if (!replacing && !leavingReader) {
    return change.composerConfirmOpen === false ? { ...change, composerDestination: null } : change;
  }
  const destination = {
    composer: null,
    composerDestination: null,
    editingDraftId: null,
    composerDirty: false,
    composerConfirmOpen: false,
    ...change,
  };
  return state.composerDirty
    ? { composerConfirmOpen: true, composerDestination: () => useUi.getState().set(destination) }
    : destination;
}

export const useUi = create<UiState>((set, get) => ({
  onboardingOpen: PREVIEW_ONBOARDING,
  view: "inbox",
  splitId: SPLIT_IMPORTANT,
  accountFilter: null,
  labelFilter: null,
  folderFilter: null,
  visibleThreadIds: [],
  expandedBundles: new Set(),
  selectedIndex: 0,
  selectedThreadId: null,
  openThreadId: null,
  focusedMessageId: null,
  messageCursorSource: "keyboard",
  selection: [],
  selectAnchorId: null,
  paletteOpen: false,
  helpOpen: false,
  sidebarOpen: false,
  sidebarPinned: loadCalendarPref<unknown>("comail.sidebarPinned", false) === true,
  panel: null,
  settingsTab: null,
  splitTarget: null,
  addAccountOpen: false,
  composer: null,
  composerDirty: false,
  composerSession: 0,
  composerRequest: 0,
  composerDestination: null,
  composerConfirmOpen: false,
  editingDraftId: null,
  snoozeTarget: null,
  moveTarget: null,
  permanentDeleteTarget: null,
  archiveFolderPrompt: null,
  labelTarget: null,
  contextMenu: null,
  ruleSeed: null,
  calendarDrawer: null,
  calendarScreen: false,
  subscriptionsScreen: false,
  calendarView: "week",
  focusCalendarControls: null,
  pendingCalendarDeletes: [],
  calendarSidebar: loadCalendarPref("comail.calendarSidebar", true),
  calendarHidden: loadCalendarPref<number[]>("comail.calendarHidden", []),
  calendarDayList: null,
  calendarFocusDay: null,
  eventCreate: null,
  eventCreateCloseRequest: null,
  eventDetail: null,
  availabilityOpen: false,
  attachmentPreview: null,
  aiSummaries: {},
  searchOpen: false,
  searchMode: "search",
  searchFocusList: false,
  searchQuery: "",
  generatedSearchFilter: null,
  theme: "system",
  keySequence: "",
  toasts: [],
  offline: false,
  syncStatuses: {},
  lastUndo: null,

  set: (partial) => set((state) => preserveComposer(state, leaveSubscriptions(partial))),
  replaceSyncStatuses: (statuses) => set({ syncStatuses: syncStatusMap(statuses) }),
  upsertSyncStatus: (status) =>
    set((state) => ({ syncStatuses: { ...state.syncStatuses, [status.accountId]: status } })),

  setView: (view, splitId) =>
    get().set({
      calendarScreen: false,
      view,
      splitId: splitId !== undefined ? splitId : view === "inbox" ? SPLIT_IMPORTANT : null,
      labelFilter: null,
      folderFilter: null,
      openThreadId: null,
      focusedMessageId: null,
      searchOpen: false,
      selection: [],
      selectAnchorId: null,
      selectedIndex: 0,
      selectedThreadId: null,
    }),

  openSearch: ({ mode = "search", query, focusList = false } = {}) =>
    set((state) => preserveComposer(state, {
      calendarScreen: false,
      subscriptionsScreen: false,
      calendarDrawer: null,
      paletteOpen: false,
      searchOpen: true,
      searchMode: mode,
      searchQuery: query ?? state.searchQuery,
      generatedSearchFilter: query === undefined ? state.generatedSearchFilter : null,
      searchFocusList: focusList,
      openThreadId: null,
      focusedMessageId: null,
      selection: [],
      selectAnchorId: null,
      selectedThreadId: null,
      selectedIndex: 0,
    })),

  openSubscriptions: () =>
    get().set({
      subscriptionsScreen: true,
      calendarScreen: false,
      calendarDrawer: null,
      calendarFocusDay: null,
      openThreadId: null,
      focusedMessageId: null,
      searchOpen: false,
      paletteOpen: false,
      selection: [],
      selectAnchorId: null,
    }),

  selectLabel: (labelId) =>
    get().set({
      calendarScreen: false,
      labelFilter: labelId,
      folderFilter: null,
      // Label filter spans folders, so show it against the "all" view.
      view: "all",
      splitId: null,
      openThreadId: null,
      focusedMessageId: null,
      searchOpen: false,
      selection: [],
      selectAnchorId: null,
      selectedIndex: 0,
      selectedThreadId: null,
    }),

  selectFolder: (folderId) =>
    get().set({
      calendarScreen: false,
      folderFilter: folderId,
      labelFilter: null,
      // A folder is a concrete mailbox; show it against the unfiltered "all" list.
      view: "all",
      splitId: null,
      openThreadId: null,
      focusedMessageId: null,
      searchOpen: false,
      selection: [],
      selectAnchorId: null,
      selectedIndex: 0,
      selectedThreadId: null,
    }),

  // A new tab is a new list: an email open from the old one closes, as on
  // any other mailbox change (three panes would show it beside a list it
  // isn't in, and J would then skip the new list's first row).
  selectInboxTab: (tab) =>
    get().set({
      openThreadId: null,
      focusedMessageId: null,
      splitId: tab.splitId ?? null,
      labelFilter: tab.labelId ?? null,
      folderFilter: tab.folderId ?? null,
      selectAnchorId: null,
      selectedIndex: 0,
      selectedThreadId: null,
      selection: [],
    }),

  toggleBundle: (key) => {
    const next = new Set(get().expandedBundles);
    if (!next.delete(key)) next.add(key);
    set({ expandedBundles: next });
  },

  selectThread: (index, id) => set({ selectedIndex: index, selectedThreadId: id }),

  openThread: (id) =>
    get().set({
      openThreadId: id,
      focusedMessageId: null,
      ...(id != null ? { selectedThreadId: id } : {}),
    }),

  toggleSelect: (id) => {
    const cur = get().selection;
    set({
      selection: cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id],
      selectAnchorId: id,
    });
  },

  setSelection: (ids) => set({ selection: [...new Set(ids)] }),

  selectRange: (targetId, additive) => {
    const s = get();
    const order = s.visibleThreadIds;
    const anchor = s.selectAnchorId ?? s.selectedThreadId ?? targetId;
    const ai = order.indexOf(anchor);
    const ti = order.indexOf(targetId);
    if (ai < 0 || ti < 0) {
      // Anchor or target not in the current list - fall back to a single toggle.
      get().toggleSelect(targetId);
      return;
    }
    const range = order.slice(Math.min(ai, ti), Math.max(ai, ti) + 1);
    const base = additive ? s.selection : [];
    // Persist the anchor so repeated Shift+clicks re-extend the range from the
    // same origin instead of re-anchoring to each freshly hovered row.
    set({ selection: [...new Set([...base, ...range])], selectAnchorId: anchor });
  },

  extendSelection: (delta) => {
    const s = get();
    const order = s.visibleThreadIds;
    if (order.length === 0) return;
    const curIdx = s.selectedThreadId != null ? order.indexOf(s.selectedThreadId) : s.selectedIndex;
    const base = curIdx < 0 ? 0 : curIdx;
    // With an active selection, keep extending from its anchor; otherwise start
    // fresh at the cursor (so a stale anchor can't select a surprise range).
    const anchorId =
      s.selection.length > 0 && s.selectAnchorId != null
        ? s.selectAnchorId
        : s.selectedThreadId ?? order[base];
    const ai = order.indexOf(anchorId);
    const anchorIdx = ai < 0 ? base : ai;
    const nextIdx = Math.min(order.length - 1, Math.max(0, base + delta));
    const range = order.slice(Math.min(anchorIdx, nextIdx), Math.max(anchorIdx, nextIdx) + 1);
    set({
      selection: [...new Set(range)],
      selectAnchorId: order[anchorIdx],
      selectedThreadId: order[nextIdx],
      selectedIndex: nextIdx,
    });
  },

  clearSelection: () => set({ selection: [], selectAnchorId: null }),

  setAccountFilter: (accountId) =>
    set((state) =>
      state.accountFilter === accountId
        ? state
        : {
            accountFilter: accountId,
            searchQuery: state.generatedSearchFilter?.query === state.searchQuery
              ? state.generatedSearchFilter.request : state.searchQuery,
            generatedSearchFilter: null,
            folderFilter: null,
            selection: [],
            selectAnchorId: null,
            selectedIndex: 0,
            selectedThreadId: null,
          },
    ),

  openComposer: (next, opts) => {
    const request = get().composerRequest + 1;
    set({ composerRequest: request });
    const ui = get();
    if (typeof next === "function") {
      const open = () => {
        const origin = get();
        void next().then((composer) => {
          const current = get();
          if (
            !composer ||
            request !== current.composerRequest ||
            current.composer !== origin.composer ||
            current.composerConfirmOpen ||
            current.openThreadId !== origin.openThreadId ||
            workspaceScreen(current) !== workspaceScreen(origin)
          ) return;
          current.openComposer(composer, opts);
        });
      };
      if (ui.composer && (ui.composerDirty || ui.composerConfirmOpen)) {
        ui.set({ composerConfirmOpen: true, composerDestination: open });
      } else {
        open();
      }
      return;
    }
    if (!opts?.here && composerRouter?.(next)) return;
    ui.set({
      composer: next,
      composerSession: ui.composerSession + 1,
      ...(next.replyTo && {
        calendarScreen: false,
        openThreadId: next.replyTo.threadId,
        selectedThreadId: next.replyTo.threadId,
        ...(ui.openThreadId !== next.replyTo.threadId && { focusedMessageId: null }),
      }),
      composerDirty: false,
      composerConfirmOpen: false,
      editingDraftId: next.draftId ?? null,
    });
  },
  closeComposer: (confirmedDestination) => {
    const destination = get().composerDestination;
    set({
      composer: null, composerDirty: false, composerConfirmOpen: false, editingDraftId: null,
      composerDestination: null,
    });
    if (destination === confirmedDestination) destination?.();
  },

  pushToast: ({ durationMs, ...t }) => {
    // Errors linger longer than confirmations: they carry more to read and the
    // user may need a beat to react. Explicit durationMs (e.g. undo-send) wins.
    const lifetime = durationMs ?? (t.kind === "error" ? 8000 : 5000);
    // The same plain message again (several actions failing for one reason)
    // folds into the toast already showing instead of stacking copies.
    const plain = (x: Omit<ToastItem, "id" | "expiresAt">) =>
      !x.actionLabel && !x.secondaryLabel && !x.countdown && x.progress === undefined;
    const twin = plain(t)
      ? get().toasts.find((x) => plain(x) && x.kind === t.kind && x.title === t.title && x.message === t.message)
      : undefined;
    if (twin) {
      clearTimeout(toastTimers.get(twin.id));
      set({
        toasts: get().toasts.map((x) =>
          x.id === twin.id
            ? { ...x, repeat: (x.repeat ?? 1) + 1, durationMs: lifetime, expiresAt: Date.now() + lifetime }
            : x,
        ),
      });
      toastTimers.set(twin.id, setTimeout(() => get().dismissToast(twin.id), lifetime));
      return twin.id;
    }
    const id = toastSeq++;
    const toast: ToastItem = { ...t, id, durationMs: lifetime, expiresAt: Date.now() + lifetime };
    set({ toasts: [...get().toasts.slice(-3), toast] });
    const timer = setTimeout(() => get().dismissToast(id), lifetime);
    toastTimers.set(id, timer);
    return id;
  },

  updateToast: (id, partial) =>
    set((state) => ({
      toasts: state.toasts.map((t) => (t.id === id ? { ...t, ...partial } : t)),
    })),

  dismissToast: (id) => {
    const timer = toastTimers.get(id);
    if (timer) clearTimeout(timer);
    toastTimers.delete(id);
    set({ toasts: get().toasts.filter((t) => t.id !== id) });
  },
}));

// Persist the calendar view prefs whenever they change.
useUi.subscribe((s, prev) => {
  if (s.sidebarPinned !== prev.sidebarPinned)
    saveCalendarPref("comail.sidebarPinned", s.sidebarPinned);
  if (s.calendarSidebar !== prev.calendarSidebar)
    saveCalendarPref("comail.calendarSidebar", s.calendarSidebar);
  if (s.calendarHidden !== prev.calendarHidden)
    saveCalendarPref("comail.calendarHidden", s.calendarHidden);
});
