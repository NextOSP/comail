import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { isBetaUi, setBetaUi } from "../lib/betaUi";
import type { View } from "../ipc/types";
import { setComposerRouter, SPLIT_IMPORTANT, SPLIT_OTHER, useUi } from "./ui";

const views = {
  inbox: true,
  starred: true,
  snoozed: true,
  sent: true,
  drafts: true,
  outbox: true,
  aside: true,
  done: true,
  trash: true,
  spam: true,
  all: true,
} satisfies Record<View, true>;

const preserved = {
  calendarDrawer: "day" as const,
  calendarFocusDay: 1746057600000,
  calendarView: "month" as const,
  calendarSidebar: false,
  sidebarPinned: true,
  sidebarOpen: true,
  accountFilter: 12,
  searchQuery: "existing search",
};

function expectMailNavigation(destination: {
  view: View;
  splitId: number | null;
  labelFilter: number | null;
  folderFilter: number | null;
}) {
  expect(useUi.getState()).toMatchObject({
    ...preserved,
    ...destination,
    calendarScreen: false,
    openThreadId: null,
    focusedMessageId: null,
    searchOpen: false,
    selection: [],
    selectAnchorId: null,
    selectedIndex: 0,
    selectedThreadId: null,
  });
}

beforeEach(() => {
  useUi.setState(useUi.getInitialState(), true);
  useUi.setState({
    ...preserved,
    calendarScreen: true,
    view: "sent",
    splitId: 81,
    labelFilter: 82,
    folderFilter: 83,
    openThreadId: 101,
    focusedMessageId: 102,
    searchOpen: true,
    selection: [101, 103],
    selectAnchorId: 103,
    selectedIndex: 4,
    selectedThreadId: 103,
  });
});

afterEach(() => {
  useUi.setState(useUi.getInitialState(), true);
});

describe("setAccountFilter", () => {
  beforeEach(() => {
    useUi.setState({
      accountFilter: 1,
      folderFilter: 55,
      view: "all",
      selection: [3, 4],
      selectAnchorId: 3,
      selectedThreadId: 4,
      selectedIndex: 6,
    });
  });

  it("drops the per-account folder and the old list's selection on a real change", () => {
    useUi.getState().setAccountFilter(2);
    expect(useUi.getState()).toMatchObject({
      accountFilter: 2,
      folderFilter: null,
      selection: [],
      selectAnchorId: null,
      selectedThreadId: null,
      selectedIndex: 0,
      view: "all",
    });
  });

  it("restores the wording of a generated filter even when Search has been closed", () => {
    const ui = useUi.getState();
    const generated = { request: "from Pat", query: "from:pat@first.example" };
    ui.set({ searchQuery: generated.query, generatedSearchFilter: generated });
    ui.setView("inbox");
    ui.setAccountFilter(2);
    ui.openSearch();
    expect(useUi.getState()).toMatchObject({ searchQuery: "from Pat", generatedSearchFilter: null });

    ui.openSearch({ query: "a phrase I typed" });
    ui.setAccountFilter(null);
    expect(useUi.getState().searchQuery).toBe("a phrase I typed");
  });

  it("is a no-op when the scope does not change", () => {
    useUi.getState().setAccountFilter(1);
    expect(useUi.getState()).toMatchObject({ accountFilter: 1, folderFilter: 55, selection: [3, 4], selectedIndex: 6 });
  });

  it("can return to all accounts", () => {
    useUi.getState().setAccountFilter(null);
    expect(useUi.getState()).toMatchObject({ accountFilter: null, folderFilter: null, selection: [] });
  });
});

describe("mail navigation from fullscreen calendar", () => {
  it.each(Object.keys(views) as View[])("setView(%s) returns to mail", (view) => {
    useUi.getState().setView(view);
    expectMailNavigation({
      view,
      splitId: view === "inbox" ? SPLIT_IMPORTANT : null,
      labelFilter: null,
      folderFilter: null,
    });
  });

  it.each([SPLIT_IMPORTANT, SPLIT_OTHER, 42, null])(
    "setView preserves explicitly requested inbox split %s",
    (splitId) => {
      useUi.getState().setView("inbox", splitId);
      expectMailNavigation({ view: "inbox", splitId, labelFilter: null, folderFilter: null });
    },
  );

  it.each([42, null])("selectLabel(%s) returns to the all-mail label filter", (labelFilter) => {
    useUi.getState().selectLabel(labelFilter);
    expectMailNavigation({ view: "all", splitId: null, labelFilter, folderFilter: null });
  });

  it.each([42, null])("selectFolder(%s) returns to the all-mail folder filter", (folderFilter) => {
    useUi.getState().selectFolder(folderFilter);
    expectMailNavigation({ view: "all", splitId: null, labelFilter: null, folderFilter });
  });

  it.each(["view", "label", "folder"] as const)(
    "%s navigation also preserves an unpinned sidebar and closed calendar drawer",
    (target) => {
      useUi.setState({ sidebarPinned: false, calendarDrawer: null });
      const ui = useUi.getState();
      if (target === "view") ui.setView("inbox");
      else if (target === "label") ui.selectLabel(42);
      else ui.selectFolder(42);
      expect(useUi.getState()).toMatchObject({
        calendarScreen: false,
        sidebarPinned: false,
        calendarDrawer: null,
        calendarFocusDay: preserved.calendarFocusDay,
        calendarView: preserved.calendarView,
      });
    },
  );
});

describe("leaving an unsaved reply", () => {
  const message = {
    id: 1, threadId: 10, accountId: 2, date: 0, from: { email: "alice@example.test", name: null },
    to: [], cc: [], replyTo: [], subject: "", isRead: true, isDraft: false, isOutgoing: false,
    isStarred: false, textBody: "", htmlBody: null, bodyState: "cached" as const, snippet: "",
    automationNote: null, attachments: [], listUnsubscribe: null, listUnsubscribePost: null, via: null,
  };

  beforeEach(() => {
    useUi.getState().openComposer({ mode: "reply", replyTo: message });
    useUi.getState().set({ composerDirty: true });
  });

  it("holds an incoming mail link until save or discard and starts a separate editor", () => {
    const ui = useUi.getState();
    const next = { mode: "new" as const, initial: { subject: "Message from a mail link" } };
    ui.openComposer(next);
    expect(useUi.getState()).toMatchObject({ composer: ui.composer, composerConfirmOpen: true });
    ui.closeComposer(useUi.getState().composerDestination);
    expect(useUi.getState()).toMatchObject({
      composer: next, composerSession: ui.composerSession + 1, composerDirty: false,
      composerConfirmOpen: false, composerDestination: null,
    });
  });

  it("keeps later navigation from taking effect after Keep writing", () => {
    const ui = useUi.getState();
    ui.openThread(null);
    expect(useUi.getState()).toMatchObject({ openThreadId: 10, composerConfirmOpen: true });
    ui.set({ composerConfirmOpen: false });
    ui.closeComposer();
    expect(useUi.getState()).toMatchObject({ openThreadId: 10, composer: null });
  });

  it("waits for the writer before switching between Classic and Focus", () => {
    const original = isBetaUi();
    const ui = useUi.getState();
    try {
      setBetaUi(!original);
      expect(isBetaUi()).toBe(original);
      expect(useUi.getState()).toMatchObject({ composer: ui.composer, composerConfirmOpen: true });
      ui.set({ composerConfirmOpen: false });
      expect(isBetaUi()).toBe(original);
      setBetaUi(!original);
      ui.closeComposer(useUi.getState().composerDestination);
      expect(isBetaUi()).toBe(!original);
      expect(useUi.getState().composer).toBeNull();
    } finally {
      setBetaUi(original);
    }
  });

  it("resumes the requested search or calendar after saving", () => {
    const ui = useUi.getState();
    ui.openSearch({ query: "receipt" });
    expect(useUi.getState().openThreadId).toBe(10);
    ui.closeComposer(useUi.getState().composerDestination);
    expect(useUi.getState()).toMatchObject({ openThreadId: null, searchOpen: true, searchQuery: "receipt" });
    ui.openComposer({ mode: "reply", replyTo: message });
    ui.set({ composerDirty: true });
    ui.set({ calendarScreen: true });
    expect(useUi.getState().calendarScreen).toBe(false);
    ui.closeComposer(useUi.getState().composerDestination);
    expect(useUi.getState()).toMatchObject({ calendarScreen: true, composer: null });
  });
});

describe("composer router (separate compose windows)", () => {
  afterEach(() => useUi.getState().closeComposer());

  it("hands the composer to the router instead of opening it here", () => {
    const routed: unknown[] = [];
    const remove = setComposerRouter((next) => {
      routed.push(next);
      return true;
    });
    try {
      const next = { mode: "new" as const };
      useUi.getState().openComposer(next);
      expect(routed).toEqual([next]);
      expect(useUi.getState().composer).toBeNull();

      useUi.getState().openComposer(next, { here: true });
      expect(routed).toHaveLength(1);
      expect(useUi.getState().composer).toBe(next);
    } finally {
      remove();
    }
  });

  it("opens here when the router declines", () => {
    const remove = setComposerRouter(() => false);
    try {
      const next = { mode: "new" as const };
      useUi.getState().openComposer(next);
      expect(useUi.getState().composer).toBe(next);
    } finally {
      remove();
    }
  });
});

describe("pushToast", () => {
  it("folds the same plain message into the toast already showing", () => {
    useUi.setState({ toasts: [] });
    const a = useUi.getState().pushToast({ kind: "error", message: "Action failed: x" });
    const b = useUi.getState().pushToast({ kind: "error", message: "Action failed: x" });
    useUi.getState().pushToast({ kind: "error", message: "Action failed: y" });
    const { toasts } = useUi.getState();
    expect(b).toBe(a);
    expect(toasts).toHaveLength(2);
    expect(toasts[0].repeat).toBe(2);
    useUi.setState({ toasts: [] });
  });

  it("keeps toasts with an action separate", () => {
    useUi.setState({ toasts: [] });
    const onAction = () => {};
    useUi.getState().pushToast({ kind: "info", message: "Archived", actionLabel: "Undo", onAction });
    useUi.getState().pushToast({ kind: "info", message: "Archived", actionLabel: "Undo", onAction });
    expect(useUi.getState().toasts).toHaveLength(2);
    useUi.setState({ toasts: [] });
  });
});
